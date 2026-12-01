# 0084. Create the seeded administrator account without a password

- Status: Superseded by [0340](0340-create-first-account-at-login.md)
- Date: 2026-11-29
- Source: Recorded ([Core #967](https://github.com/xila-project/core/issues/967), fixed in [Core #972](https://github.com/xila-project/core/pull/972), merged 2026-11-29)
- Crates: `xila-authentication`, `xila-testing`
- Review trigger: Xila gets a remote login service, or a first boot setup that asks for the password before the account exists.

## Context

A reference image that carries the seed marker `/system/accounts/.seed-pending` makes `authentication::seed::initialize_seeded` create the `administrator` account. That account is a member of the administrator group. Before this decision, the seed gave it an empty password and nothing asked for a new one. Any person with physical access to a seeded device could log in as `administrator`, and the account kept the empty password.

## Decision

An empty password never opens a session.

- The seed writes the `administrator` record with an empty `hash` and an empty `salt`. `User::has_no_password` is `true` for such a record.
- `authenticate_user` returns `Error::PasswordNotSet` for an account without a password. It also returns `Error::PasswordNotSet` when the typed password is empty and matches the record. This covers records that an earlier seed saved with an empty password, without a migration.
- `set_first_password` sets the password of an account in one of these two states and returns the account identifier. It takes the password that the login gave to `authenticate_user`, which must be empty for a record with an empty password. It refuses an empty new password (`Error::EmptyPassword`) and an account that has a password (`Error::PasswordAlreadySet`). It checks the state while it holds the account mutation lock.
- `create_user` and `change_user_password` refuse an empty password with `Error::EmptyPassword`.
- The login screens ask for a new password when they receive `Error::PasswordNotSet`, call `set_first_password`, and start the session only after it succeeds. Elevation (`sudo`) calls `authenticate_user`, so it refuses such an account.

The record format does not change, so its version stays 1.

## Impact on the design priorities

- RAM: no new field. A seeded record holds two empty strings instead of a 128 character hash and a 32 character salt.
- Flash memory: the `xila-authentication` code grows by 886 bytes of `.text` and 214 bytes of `.rodata` (release build for `riscv32imac-unknown-none-elf`), mostly `set_first_password` and the three messages in each language.
- CPU time: the seed no longer reads the random device or hashes a password. A login with an empty password computes one hash, as before.
- Security and stability: a seeded device has no account with a known password. The first person who logs in as `administrator` chooses its password. That person could already open the account before this decision, so `set_first_password` gives no new access. A path that does not know the new state still refuses the account, because no password matches an empty hash.
- Maintainability: the record format and its version do not change, so no migration code exists. The login screens handle one more error, `Error::PasswordNotSet`.

## Alternatives that were rejected

- A "password change required" field in the account record. It needs a record version 2 and a migration of version 1 records. It is also weaker: the empty password still matches until the change, so every path that authenticates must check the field. With an empty hash, no password matches, so a path that forgets the new state still refuses the account.
- Ask for the password during the first boot, before the seed creates the account. The seed runs before any shell or screen session exists, and a device without a display or console could then never finish its first boot.
- Create the account locked until a local console sets a password. A device with only the graphical login has no such console.

## Consequences

- The first login of a seeded image asks for a new password and its confirmation. Scripts that log in to a seeded image must send them.
- Until the first login, any person with physical access can choose the `administrator` password. Install a seeded image only on a device that is under your control.
- The startup application (Platforms `startup_application`) runs its configured account without a login, by design. A root owned configuration chooses that account, and authentication is not involved.
- `xila-testing` creates its `administrator` account with a random password, `testing::administrator_password`.

## References

- [Accounts without a password](../../libraries/authentication/src/lib.rs)
- [Seed installation](../../libraries/authentication/src/seed.rs)
- [Seeded administrator account issue](https://github.com/xila-project/core/issues/967)
- [Fix pull request](https://github.com/xila-project/core/pull/972)
