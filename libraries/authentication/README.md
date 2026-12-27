# Authentication

Authentication loads user and group records and checks account passwords.
It reads the records from `/system/accounts/users/` and
`/system/accounts/groups/`.

Each record can contain up to 4,096 bytes and two levels of JSON arrays or
objects. The top-level object counts as the first level. During start-up,
authentication logs and skips records outside these limits and leaves them on
disk. Account management does not save records above the size limit.

## Account groups

A new account has a private primary group with the same name and identifier.
The group owns the account's new files. When no identifier is supplied,
authentication selects an identifier available for both the account and its group.
An existing group with the account name or requested identifier prevents creation.

Account and group records become visible after their contents are flushed.
If an interruption leaves a private group without its account, a retry with
the same name can reuse the group and its identifier. It can also reuse the
home that belongs to that identifier.

The seed creates the `sudo` group (identifier 27). It creates no account.
`create_first_user` requires this group and grants the first account
supplementary membership. The account record stores this grant in the optional
`sudo` field. Records without this field do not grant membership through the
account record.

## Recovery

The `recovery` Cargo feature adds `authentication::recovery`: a factory reset,
the removal of every account record, and a boot-time console prompt that runs
them without a password. Physical access gives this power. Nothing protects
the user files unless the storage is encrypted, and Xila does not encrypt it.
The factory reset also removes each entry `owner-*` in
`/configuration/system`. Use this prefix for a system file that belongs to the
present owner of the device, for example a private key of the device.
Decision record 0348 describes the security model. Boards choose the feature
and the trigger.

## Records without a kernel

The Cargo feature `offline_records` adds `authentication::offline`. A host
tool uses `create_account_records` to put one account into a file system
image. It gives the path and the content of the account record and of the
private group record. It uses the serialization and the password derivation
of the running system. The image must also contain the home directory, and
the `sudo` group or the seed marker for a `sudo` account. Decision record
0408 describes the choice.

## Password records

The `hash` field stores `pbkdf2-sha256$<iterations>$<digest>`. The digest
uses lowercase hexadecimal. The `salt` field stores 16 random bytes as
32 lowercase hexadecimal characters. PBKDF2 uses the ASCII salt as stored.

The derivation yields to the executor after each 64 rounds. Do not hold a lock
that another task takes with `task::block_on` when you check or set a password,
for example the graphics lock.

Accounts with SHA-512 credentials from before this change cannot log in.
Reinstall the storage image, or remove the account records with
`recovery::reset_accounts` (the `recovery` feature), then create the accounts
again.

## Accounts without a password

An empty `hash` permits first-password setup. A record from an older seeded
image can use this state. Login returns `PasswordNotSet` until the user sets a
password.

The reserved `hash` value `!` disables login. Authentication,
first-password setup, and password changes return `LoginDisabled`.
The account keeps its identifier and can own files or run tasks started by
trusted system configuration. The users manager also exposes its login state
so that commands that grant identities can refuse it.

## Duplicate user identifiers

The loader keeps the first account in directory order for a duplicate
identifier. It logs the identifier of each duplicate record it skips and
continues to load the other accounts. The skipped record stays on disk. It
cannot grant a session or change the password for the registered account.

The loader reads the disabled-login flag from the account hash when it loads
the record. The flag stays in the users manager for callers that grant
identities.

The built-in root identity does not accept credentials from an account file.

## Account management

The Cargo feature `user_management` adds the `management` module. It
gives administration interfaces the operations of `useradd`, `usermod`,
`userdel`, `passwd`, `groupadd`, `groupdel` and `gpasswd`: list, create,
rename and delete accounts, set a password without the old one, disable a
login, create and delete groups, and add and remove group members. It also
enables `user_management` in `xila-users`. With the feature off, the crate
contains no code or static data for these operations.

Every operation that changes an account or a group, and `list_accounts`,
requires that the calling task runs as root. A `sudo` member uses `sudo`.
The operations refuse to delete, disable or remove from `sudo` the last
`sudo` member that can log in, because Xila has no root login.
`delete_account` keeps the home unless the caller requests its removal. A
kept home goes to root with mode `0700`, so a later account with the same
identifier cannot read it. An account with the same name cannot be created while
`/users/<name>` exists: `create_account` returns `UserHomeAlreadyUsed`. Move the
home first, for example with `sudo mv /users/bob /users/bob.old`. The files keep
the identifier of the deleted account, so keep the moved directory closed.
`disable_login` discards the password; `set_password` enables the login
again.

## Design decisions

- [0084. Create the seeded administrator account without a password](../../documentation/decisions/0084-seeded-administrator-without-password.md)
- [0340. Create the first account at login](../../documentation/decisions/0340-create-first-account-at-login.md)
- [0085. Reserve a hash for accounts with login disabled](../../documentation/decisions/0085-reserve-a-hash-for-login-disabled-accounts.md)
- [0346. Manage accounts and groups as root](../../documentation/decisions/0346-account-management-operations.md)
- [0361. Derive account passwords with PBKDF2](../../documentation/decisions/0361-derive-account-passwords-with-pbkdf2.md)
- [0408. Make account records without a kernel](../../documentation/decisions/0408-make-account-records-without-a-kernel.md)
- [0452. Yield during the password derivation](../../documentation/decisions/0452-yield-during-the-password-derivation.md)
