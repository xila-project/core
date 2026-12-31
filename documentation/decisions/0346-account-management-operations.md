# 0346. Manage accounts and groups as root

- Status: Accepted. [0456](0456-save-persistent-data-completely-or-not-at-all.md) supersedes the steps of `delete_account` and of the replacement of a record.
- Date: 2026-12-06
- Source: [Core #1024](https://github.com/xila-project/core/issues/1024)
- Crates: `xila-authentication`, `xila-users`
- Review trigger: Xila gets a root login, a second administrative group, or
  a record field for the disabled-login state.

## Context

A command line (`useradd`, `usermod`, `userdel`, `passwd`, `groupadd`,
`groupdel`, `gpasswd`) and a Settings Users tab must list, create, change
and delete accounts and groups. See
[Applications #296](https://github.com/xila-project/applications/issues/296).
Decision [0340](0340-create-first-account-at-login.md) follows the Linux
account model: every account has a private group, and the `sudo` group
(identifier 27) grants elevation. Before this decision, the authentication
library could only create and rename accounts and change a password, and it
did not check the caller.

## Decision

Add the `management` module to `xila-authentication`, behind the Cargo
feature `user_management`. The feature enables `user_management` in
`xila-users`, which adds enumeration, user removal, membership removal and
login state changes to the users manager.

The library checks the caller. Every operation that changes an account or a
group requires that the task in the context runs as root, as on Linux.
A `sudo` member gets root through `sudo`. `list_accounts` also requires
root because it reads the account records to report the password state, like
`passwd --status --all`. The list skips unreadable or invalid records.
`list_groups` reads only memory and is available to every caller. An account
still changes its own password with `user::change_user_password` without root.

| Operation | Linux equivalent |
|---|---|
| `list_accounts`, `list_groups` | `passwd --status --all`, `getent group` |
| `create_account` (optional `sudo` grant) | `useradd`, `useradd --groups sudo` |
| `rename_account` | `usermod --login` |
| `delete_account` (home kept, or removed on request) | `userdel`, `userdel --remove` |
| `set_password` | `passwd <name>` run by root |
| `disable_login` | `usermod --lock` |
| `create_group`, `delete_group` | `groupadd`, `groupdel` |
| `add_group_member`, `remove_group_member` | `gpasswd --add`, `gpasswd --delete` |

Membership in `sudo` is stored in the account record, as decision 0340
does for the first account, so that the grant goes away with the account.
Membership in another group is stored in the group record. Removing a
member from `sudo` clears both places.

`disable_login` writes the reserved hash of decision
[0085](0085-reserve-a-hash-for-login-disabled-accounts.md) and discards the
password. `set_password` enables the login again with a new password.

`delete_account` removes the account from every group record, then removes
the account record, then the private group. It keeps a primary group that
account creation did not create, and a private group with other members.
Without home removal, a home that the account owns goes to `root:root` with
mode `0700` before the account record is removed (Core #1113, 2026-12-24).
The files in it keep their owners, and no other account can search the home.
With home removal, the home is removed first, while the account exists, so a
retry completes an interrupted removal. A home that is not a directory owned
by the account is never removed. The walk confines descendant lookups to
the home. Each open and removal leaves the final symbolic link unresolved.
If the walk needs more than 4,096 directory visits, the operation returns
`HomeRemovalIncomplete` with the account still registered. A retry continues
with the remaining entries. `ResourceBusy` is not used for this limit,
because a mount point or an open directory in the home also returns it, and
a retry does not help there (Core #1124). The in-memory `sudo` grant from the account record
stays in effect until deletion removes that record.

The operations refuse:

- to delete, disable or remove from `sudo` the last `sudo` member that can
  log in (`LastSudoMember`). Xila has no root login, so without such a
  member no person could make a system change again;
- to delete a group that is the primary group of an account
  (`PrimaryGroup`), and to delete `sudo` (`ReservedGroup`);
- an unknown account or group (`UnknownAccount`, `UnknownGroup`);
- a caller that is not root (`PermissionDenied`).

Every change holds the account mutation lock. A record is replaced through
a temporary file and a rename, as in decision 0340. The temporary file is
removed first, because a power cut can leave it without attributes.

## Impact on the design priorities

- RAM: no static data. The `.bss` of the archive stays at 16 bytes. The operations allocate the lists that they return
  and one account or group record at a time. Home removal keeps one open
  directory and one relative path.
- Flash memory: Rust 1.97.0 release builds for `riscv32imac-unknown-none-elf`
  against Core `main` at `223edeeb`. The values are sums of the archive
  sections reported by `llvm-size -A`.
  - Feature off: the `xila-authentication` archive is the same as on `main`
    (13,706 bytes of `.text`, 2,537 bytes of `.rodata`, 16 bytes of `.bss`).
    The `xila-users` archive is also the same.
  - Feature on: the `xila-authentication` archive adds 752 bytes of `.text`
    and 352 bytes of `.rodata`. This undercounts the cost, because the body
    of an `async` function is compiled in the crate that polls it.
  - A temporary probe in the library polls every operation once. Compared
    with a probe that polls only the five existing account operations, it
    adds 48,190 bytes of `.text` and 1,882 bytes of `.rodata`. The probe has
    no link-time optimization and includes the file system code that each
    operation instantiates, so it is an upper bound. An interface that uses
    fewer operations links less.
- CPU time: listing reads one record for each account. Deleting an account
  reads the record of each group that the account belongs to.
- Security and stability: the caller check is in the library, so every
  interface gets it. A LittleFS test cuts power at each device write of an
  account deletion with home removal and group memberships, remounts the
  disk and verifies that a retry completes the deletion.
- Maintainability: the module reuses the record, hash and creation code of
  the library. Applications without account management do not enable it.

## Alternatives that were rejected

- A check in the interface only. A second interface would have to repeat
  it, and a mistake would grant account changes to every account.
- Allow `sudo` members without elevation. This would differ from Linux and
  from the root checks of decision 0340.
- Never give the identifier of a deleted account to a new account. It needs
  persistent state and reduces the number of identifiers.
- A separate record field to disable login and keep the password, like
  `usermod --lock`. Decision 0085 rejected a record format change. A new
  password is required to enable the login again.
- Remove the home by default. Linux `userdel` keeps it, and the home can
  hold the only copy of the files of the account.

## Consequences

- [Applications #296](https://github.com/xila-project/applications/issues/296)
  builds the command line and the Settings Users tab on this module.
  It runs the operations through `sudo`.
- Files outside the home, and files in a kept home, keep their numeric
  user and group owners. A new account with a reused identifier can gain
  access to files outside a home. It cannot enter a kept home, and an account
  with the same name cannot be created until an administrator moves or removes
  the kept home.
- Running tasks of a deleted account keep their identity until they end.
- A power cut after the account record is removed leaves the private group.
  `delete_group` removes it, and `create_account` with the same name reuses it
  after the kept home is moved.
- `user::create_user`, `user::change_user_name` and `group::create_group`
  still do not check the caller. They serve system code such as the first
  login.
