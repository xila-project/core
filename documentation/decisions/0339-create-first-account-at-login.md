# 0339. Create the first account at login

- Status: Accepted
- Date: 2026-12-01
- Source: Core #1023
- Supersedes: [0084. Create the seeded administrator account without a password](0084-seeded-administrator-without-password.md)
- Crates: `xila-authentication`, `xila-testing`
- Review trigger: Applications remove the `PasswordNotSet` path for accounts from older seeded images, and all supported image provisioning creates accounts before first boot.

## Context

Decision 0084 made a seeded `administrator` account with no password. The login still required a fixed account name. A new device must let the person at the login choose the first account name.

## Decision

The seed marker creates the `administrator` group and no account. A pending marker is removed after the group is valid or created. Existing account records remain available, including an `administrator` record written by an older seed.

`authentication::user::create_first_user` validates a name, refuses an empty password, and checks for account records while it holds `ACCOUNT_MUTATIONS`. It creates the account in the administrator group and provisions its home. A second call returns `Error::AccountAlreadyExists`. The account identifier is allocated by the users manager.

`authentication::has_accounts` reads directory entries until it finds one account record. It does not load or parse every record. Core boot and task setup do not require an account or a Shell. Only a login needs an account. The authentication tests cover a seeded file system with the administrator group and no account.

`set_first_password` and `Error::PasswordNotSet` remain for devices updated from a release that seeded an `administrator` record without a password. Applications must keep that login path until those devices are no longer supported. This path can be removed after the last supported release that used decision 0084 has passed its upgrade window and image provisioning always creates accounts before first boot.

## Impact on the design priorities

- RAM: no account record fields or global state were added. `User` keeps the same size. `has_accounts` reads one directory entry and allocates no record buffer. The release RISC-V build has 16 bytes of `.bss`, all from existing crate state, and the change adds 0 bytes of persistent RAM.
- Flash memory: the release build for `riscv32imac-unknown-none-elf` has 13,132 bytes of `.text` and 2,402 bytes of `.rodata` in `xila-authentication`, 15,534 bytes total. The measurement used `llvm-size -A target/riscv32imac-unknown-none-elf/release/libauthentication.rlib` and sums the text and read-only data sections.
- CPU time: first-account setup hashes one password. The seed no longer creates a home or reads a random device.
- Security and stability: the first person at a new login chooses both the account name and password. Concurrent requests serialize under the account mutation lock, so only one account is created.
- Maintainability: account creation reuses the existing `create_user` implementation. The account record format remains version 1.

## Consequences

- Applications graphical and command-line login screens must handle no account and call `create_first_user` before a device update ships.
- A device can provision an account in its file system image before first boot. Image provisioning is tracked by [Tools #29](https://github.com/xila-project/tools/issues/29).
- `xila-testing` continues to create its administrator account explicitly for tests that need an authenticated task.

## References

- [Create the first account at login](https://github.com/xila-project/core/issues/1023)
- [Accounts without a password](../../libraries/authentication/src/lib.rs)
- [Seed installation](../../libraries/authentication/src/seed.rs)
