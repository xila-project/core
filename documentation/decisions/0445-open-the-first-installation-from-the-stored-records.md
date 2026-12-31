# 0445. Open the first installation from the stored records

- Status: Accepted. [0456](0456-save-persistent-data-completely-or-not-at-all.md) supersedes the function that applies the rule, the `sudo` record, and the effect of the marker: with it, `create_first_user` permits the first account also when a home exists.
- Source: [Platforms #780](https://github.com/xila-project/platforms/issues/780)
- Date: 2026-12-26
- Crates: `xila-authentication`, `xila-virtual-file-system`
- Review trigger: The root file system is no longer LittleFS, or an account leaves its traces in other directories.

## Context

The `sudo` group is necessary to create the first account ([0340](0340-create-first-account-at-login.md)). The seed creates it only when the seed marker is present. On a new device, the firmware formatted the storage, mounted all devices and then wrote the marker, but only at the start that did the format. A power cut between these steps left a formatted storage without a marker. A cut during the write left an incomplete marker, which counted as a wrong marker. No later start created the group. The login offered the first account, and the creation failed each time.

LittleFS can also lose data without an error. When the checksum of a commit is wrong, `lfs_dir_fetchmatch` uses the last correct commit of the block. A flash fault can thus give a directory an earlier content, for example an empty one.

## Decision

`initialize_seeded` also creates the `sudo` group when there is no correct seed marker and the storage holds no trace of an account:

- `/system/accounts/users` has no file;
- `/system/accounts/groups` has no file;
- `/users` has no entry other than the home of root and the homes of services (`service.<package>`). The start creates these homes without an account. The name of an account has no period, so the rule ignores no home of an account.

An error while it reads one of these directories is returned, and the group is not created. A marker with another content counts as no marker: the traces decide. A storage with a damaged marker thus gets the same result as a storage without one.

After the change of [Platforms #780](https://github.com/xila-project/platforms/issues/780), the firmware does not write the marker. An image and the factory reset ([0348](0348-factory-reset-and-password-recovery.md)) still write it, because they can leave a trace.

The start also replaces a home of root that is empty and has no attributes. A power cut during its creation leaves this state, and the start then failed each time.

### Security analysis

The rule gives the first account, with `sudo`, to the person at the device. It must not do so on a device that had an account.

- A normal user, a guest and the network cannot remove these entries. Only root can write in these directories.
- Each of the three directories has its own LittleFS metadata. A fault in one of them, or in `/system/accounts` or `/system`, leaves the homes or the records. The device stays closed.
- The marker does not open a device that has an account. It only permits the creation of the `sudo` group, and the group gives no right to anybody. `create_first_user` does its own check: it refuses each new first account when one account record exists, also a damaged one, and it does not read the marker. So a marker that a user could write would give nothing on such a device. A normal user cannot write it in any case, because only root can write in `/system/accounts`. A marker with a wrong content gives less than a correct one: the rule about the traces applies.
- Limit: a fault in the metadata of the root directory can make the complete storage look empty. The homes, the records and the applications are then all out of reach, as after a format. The person at the device gets an empty device and no file of an earlier user from this storage. A mounted card is another file system: its files stay readable for the new account, as after a factory reset (0348).
- Root can remove all three traces. The device is then new, which is the purpose of such a command.

## Alternatives that were rejected

- Write the marker immediately after the format, or in the same step. The interval becomes shorter but stays, and the failure needs an erase of the storage.
- Look only at the account records and the group records. A fault in `/system/accounts` alone would then open a device that still holds the homes.
- Open the installation when the root directory is empty. The start creates `/system` before the accounts, so a cut between them would leave the device closed.

## Impact on the design priorities

- RAM: no static data. The check holds one open directory at a time.
- Flash memory: 272 bytes more in the size probe with calls of these functions (`thumbv7em-none-eabihf`, `release-embedded`). The check uses the loop of `has_accounts`. The Platforms change removes the copies of the marker code in four board files.
- CPU time: a device with an account stops at the first entry of the first directory.
- Security and stability: see the analysis. A test cuts the power at each write between the format and the `sudo` record. Another test starts with an incomplete marker and with the home of a service.
- Maintainability: one rule in Core replaces the state that each board had to keep.

## Consequences

- An image without the marker and without a trace of an account can create the first account ([Platforms #555](https://github.com/xila-project/platforms/issues/555)).
- A firmware without a random source calls `load_all_users_and_groups` and does not apply this rule.
