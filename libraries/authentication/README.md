# Authentication

Authentication loads user and group records and checks account passwords.

| Record | Contents |
|---|---|
| `/system/accounts/users/<identifier>.json` | One account: name, home, password verifier, `sudo` grant and a started removal |
| `/system/accounts/groups/<name>` | One shared group with its members |

Each change saves or removes one record in one step with `File::save`. After a
power cut, the storage holds the previous or the new account. The registry in
memory changes after the storage.

When the device fails, the file system can be unable to tell which record it
holds. The change then returns `FileSystem(InvalidState)`, and so does each later
change of an account or a group until the next start loads the storage. The login
of the other accounts, `recovery::reset_accounts` and `recovery::factory_reset`
continue to work.

A new record needs a clock with UTC, as each new file does. Without it, the
creation of an account returns `FileSystem(DeviceUnavailable)` and changes
nothing.

Each record can contain up to 4,096 bytes and two levels of JSON arrays or
objects. The top-level object counts as the first level. During start-up,
authentication logs and skips records outside these limits and leaves them on
disk. Account management does not save records above the size limit.

## Account groups

A new account has a private primary group with the same name and identifier.
The group owns the account's new files. When no identifier is supplied,
authentication selects an identifier available for both the account and its group.
An existing group with the account name or requested identifier prevents creation.
The private group has no record of its own, because the account record gives its
name and its identifier.

The users manager always has the `sudo` group (identifier 27). It has no record.
The account record stores the grant in the field `sudo`.

When `/users/<name>` exists, a new account with this name gets the identifier of
its owner, if that identifier is free. An account thus gets its files back after
`recovery::reset_accounts`. The identifiers of the account records and of the
owners in `/users` are reserved: no other account and no group gets them.

## First account

`create_first_user` creates the first account and grants it `sudo`. It returns
`AccountAlreadyExists` when one account record exists, also a damaged one. It
returns `EarlierAccountFound` when the storage holds a group record or the home
of an account, unless the seed marker `/system/accounts/.seed-pending` permits
it. An image and a reset of the accounts write the marker. The creation of the
first account removes it. The start removes it when an account exists.

## Records of older volumes

The system does not read the account records from before decision record 0456,
which are named after the user. They stay, prevent a new first account, and give
an error in the log. Write the storage image again. An old record of `sudo` has
no effect.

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
tool uses `create_account_record` to put one account into a file system
image. It gives the path and the content of the account record. It uses the
serialization and the password derivation of the running system. The first
session creates the home if the image does not contain it. Decision record 0408
describes the choice.

## Password records

The `hash` field stores `pbkdf2-sha256$<iterations>$<digest>`. The digest
uses lowercase hexadecimal. The `salt` field stores 16 random bytes as
32 lowercase hexadecimal characters. PBKDF2 uses the ASCII salt as stored.

The derivation yields to the executor after each 64 rounds. Do not hold a lock
that another task takes with `task::block_on` when you check or set a password,
for example the graphics lock.

## Accounts without a password

An empty `hash` permits first-password setup. A record from an older seeded
image can use this state. Login returns `PasswordNotSet` until the user sets a
password.

The reserved `hash` value `!` disables login. Authentication,
first-password setup, and password changes return `LoginDisabled`.
The account keeps its identifier and can own files or run tasks started by
trusted system configuration. The users manager also exposes its login state
so that commands that grant identities can refuse it.

## Records that do not load

The loader skips a record whose identifier is not the one of its file name, a
second account with the same name, and a damaged record. It logs the identifier
of the record and continues. The record stays on disk and keeps its identifier
reserved. It cannot grant a session.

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
`delete_account` first saves the start of the removal in the account record. The
account then has no login and no `sudo` grant. After an interruption, a second
call or the next change of an account or a group finishes the removal.

`delete_account` keeps the home unless the caller requests its removal. A
kept home goes to root with mode `0700`, so a later account with the same
identifier cannot read it. An account with the same name cannot be created while
`/users/<name>` exists: `create_account` returns `UserHomeAlreadyUsed`. Move the
home first, for example with `sudo mv /users/bob /users/bob.old`. The files keep
the identifier of the deleted account, so keep the moved directory closed.
`disable_login` discards the password; `set_password` enables the login
again.

## Design decisions

- 0084. Create the seeded administrator account without a password (superseded by 0340; see the index)
- [0340. Create the first account at login](../../documentation/decisions/0340-create-first-account-at-login.md)
- [0085. Reserve a hash for accounts with login disabled](../../documentation/decisions/0085-reserve-a-hash-for-login-disabled-accounts.md)
- [0346. Manage accounts and groups as root](../../documentation/decisions/0346-account-management-operations.md)
- [0361. Derive account passwords with PBKDF2](../../documentation/decisions/0361-derive-account-passwords-with-pbkdf2.md)
- [0408. Make account records without a kernel](../../documentation/decisions/0408-make-account-records-without-a-kernel.md)
- [0445. Open the first installation from the stored records](../../documentation/decisions/0445-open-the-first-installation-from-the-stored-records.md)
- [0452. Yield during the password derivation](../../documentation/decisions/0452-yield-during-the-password-derivation.md)
- [0456. Save persistent data completely or not at all](../../documentation/decisions/0456-save-persistent-data-completely-or-not-at-all.md)
