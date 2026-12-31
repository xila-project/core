# 0340. Create the first account at login

- Status: Accepted. [0456](0456-save-persistent-data-completely-or-not-at-all.md) supersedes the records of the private group and of `sudo`, the seed and the temporary files.
- Date: 2026-12-01
- Source: [Core #1023](https://github.com/xila-project/core/issues/1023)
- Supersedes: 0084. Create the seeded administrator account without a password (see the index)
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
creation unless the group belongs to an interrupted creation of the same
account. Automatic allocation selects an identifier available for both the
account and the group, and that owns no entry in `/users`. An account that did
not load keeps its home, so a new account must not get its identifier.

The seed creates only the `sudo` group, with identifier 27 as on Debian.
The group grants supplementary membership for elevation through `sudo`.
It cannot serve as a primary group. Core requires root to format storage,
change the system time zone or clear kernel crash reports. Members of `sudo`
can read kernel crash reports.

`authentication::user::create_first_user` checks for a registered persistent
account or an existing account record while it holds the account mutation lock. It refuses an empty password and
requires the seeded group. It creates the private group, provisions the home,
and saves the new account with a `sudo` grant. The account record stores the grant
so it is applied only when its account loads successfully. A record without the
field defaults to no grant. A second call returns `Error::AccountAlreadyExists`.

`authentication::has_accounts` stops at the first record file and does not read
it. Malformed, unsupported and login-disabled records count, so damaged records
never open the first-account setup. When no record loads, nobody can log in. A
board with the Cargo feature `recovery` and a trigger can use the recovery of
decision 0348 ([core#1099](https://github.com/xila-project/core/issues/1099)).
On another board, install the image again. Storage errors stop the check and
prevent first-account setup. Limit: boot creates a lost users directory again,
and an empty directory opens the setup. Only a login needs an account.

Seeded boot registers groups before it loads account records. If the seed
marker is present, or if the storage holds no trace of an account
([0445](0445-open-the-first-installation-from-the-stored-records.md)), boot
creates a missing `sudo` group before it registers provisioned accounts. An
account with a supplementary `sudo` grant can log in on that boot.

Boot skips a group record that the users manager refuses, that is not named
after its file, or that has only one of the `sudo` name and identifier. An error
would stop the boot of the device, and a copy of a record must not give its
members a right. For the same reason, a marker with another content is not an
error. It counts as no marker: boot logs a warning and loads the accounts.

An account record with a grant does not load without the `sudo` group. When such
a record is read and the group is not registered, boot registers the group and
writes its record again. A lost or damaged `sudo` record thus does not lock out
the accounts with a grant. The `sudo` record that Core writes holds no member,
so no grant is lost. A member that only the damaged record listed loses the
right.

Account and group creation write and flush a temporary file outside both
record directories. An exclusive rename publishes the completed record while
the account mutation lock remains held.

A private group carries a marker in its record. If the group survives an
interruption, a retry with the same name can reuse it when the group has no
members and its identifier has no account. A retry preserves an existing home
that belongs to the account identifier. Root can replace an empty directory
that lacks ownership attributes when it recovers a home.

## Impact on the design priorities

- RAM: the account record parser reads one optional Boolean. The users manager
  stores the extra membership in the existing group member set and tracks
  whether it has registered a persistent account with one Boolean. The
  `xila-authentication` release archive contains 16 bytes of `.bss` in both builds.
- Flash memory: the Rust 1.97.0 release build of `xila-authentication` for
  `riscv32imac-unknown-none-elf` adds 622 bytes of `.text` and 164 bytes of
  `.rodata`, 786 bytes total, against Core `main` at `a12fc689`. The archive
  has 13,730 bytes of `.text` and 2,537 bytes of `.rodata`. The `xila-users`
  archive grows by 4 bytes of `.text`.
  These values are sums of the corresponding `llvm-size -A` archive sections.
- CPU time: first-account setup hashes one password. The seed stores a group
  record without reading the random device or provisioning a home.
- Security and stability: the account mutation lock prevents simultaneous
  first-account creation. A LittleFS test cuts power at each device write
  during first-account creation, remounts the disk, and verifies that the
  original name can complete its first login.
- Maintainability: both account creation functions use the same path.
  The optional grant keeps account record version 1 readable.

## Consequences

- Applications must support first login, the `sudo` group and the root
  checks before a device update ships. See [Applications #301](https://github.com/xila-project/applications/issues/301).
- Platforms must update device mounts that still assign group identifier 1000.
- Reflash or migrate images that used the earlier seeded layout.
  `set_first_password` and `PasswordNotSet` still support an account
  record without a password. That earlier empty-hash design
  ([Core #972](https://github.com/xila-project/core/pull/972), 2026-11-29; 0084)
  added 886 B of `.text` and 214 B of `.rodata` to `xila-authentication` on
  `riscv32imac-unknown-none-elf`, and rejected a "password change required"
  field because it needed record version 2 and still accepted the empty
  password until changed.
- A device can provision an account in its image before first boot.
  See [Tools #29](https://github.com/xila-project/tools/issues/29).
