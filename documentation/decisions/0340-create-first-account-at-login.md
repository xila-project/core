# 0340. Create the first account at login

- Status: Accepted
- Date: 2026-12-01
- Source: [Core #1023](https://github.com/xila-project/core/issues/1023)
- Supersedes: [0084. Create the seeded administrator account without a password](0084-seeded-administrator-without-password.md)
- Crates: `xila-authentication`, `xila-users`, `xila-local-time`, `xila-virtual-file-system`, `xila-crash`, `xila-testing`
- Review trigger: Account management needs to change supplementary group membership.

## Context

Decision 0084 seeded an `administrator` account with no password. A new
device must let the person at the login choose the first account name.
Core must boot and run tasks without an account or a Shell.

## Decision

Follow the Linux account model. Each new account gets a private primary group
with the same name and numeric identifier. That group owns the account's new
files. An existing group with the same name or requested identifier prevents
creation. Automatic allocation selects an identifier available for both the
account and the group.

The seed creates only the `sudo` group, with identifier 27 as on Debian.
The group grants supplementary membership for elevation through `sudo`.
It cannot serve as a primary group. Core requires root to format storage,
change the system time zone or clear kernel crash reports. Members of `sudo`
can read kernel crash reports.

`authentication::user::create_first_user` checks for existing account records
while it holds the account mutation lock. It refuses an empty password and
requires the seeded group. It creates the private group, provisions the home,
and saves the new account with a `sudo` grant. The account record stores the grant
so it is applied only when its account loads successfully. A record without the
field defaults to no grant. A second call returns `Error::AccountAlreadyExists`.

`authentication::has_accounts` stops at the first regular account file.
It does not load or parse account records. Only a login needs an account.

## Impact on the design priorities

- RAM: the account record parser reads one optional Boolean. The users manager
  stores the extra membership in the existing group member set. The
  `xila-authentication` release archive contains 16 bytes of `.bss` in both builds.
- Flash memory: the Rust 1.97.0 release build of `xila-authentication` for
  `riscv32imac-unknown-none-elf` adds 278 bytes of `.text` and 113 bytes of
  `.rodata`, 391 bytes total, against Core `origin/main` at `e1611c3e6`.
  The archive has 13,414 bytes of `.text` and 2,514 bytes of `.rodata`.
  These values are sums of the corresponding `llvm-size -A` archive sections.
- CPU time: first-account setup hashes one password. The seed stores a group
  record without reading the random device or provisioning a home.
- Security and stability: the account mutation lock prevents simultaneous
  first-account creation. An error after private group creation triggers
  rollback. A power loss between the group and account writes can leave a
  private group record. A retry with that name then requires removal of the
  unused group record.
- Maintainability: both account creation functions use the same path.
  The optional grant keeps account record version 1 readable.

## Consequences

- Applications must support first login, the `sudo` group and the root
  checks before a device update ships. See [Applications #301](https://github.com/xila-project/applications/issues/301).
- Platforms must update device mounts that still assign group identifier 1000.
- Reflash or migrate images that used the earlier seeded layout.
  `set_first_password` and `PasswordNotSet` still support an account
  record without a password.
- A device can provision an account in its image before first boot.
  See [Tools #29](https://github.com/xila-project/tools/issues/29).
