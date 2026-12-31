# 0348. Factory reset and recovery of a lost password

- Status: Accepted. [0456](0456-save-persistent-data-completely-or-not-at-all.md) supersedes the temporary account records and the `sudo` record.
- Date: 2026-12-06
- Source: [Core #1099](https://github.com/xila-project/core/issues/1099)
- Crates: `xila-authentication`, `xila-virtual-file-system`, `xila`
- Review trigger: Xila encrypts the user storage ([Core #1097](https://github.com/xila-project/core/issues/1097)), or account management ([Core #1024](https://github.com/xila-project/core/issues/1024)) adds an operation that removes accounts.

## Context

A lost account password means a full reflash. The root file system holds the
account records (`/system/accounts/`), the homes (`/users/`), the system
configuration and the installed application bundles (`/applications/bundles/`).
The image builder writes all of them into one partition.

The `storage-format` feature (decision
[0359](0359-serialize-storage-formatting.md)) formats only a registered removable
device, such as the microSD card. It refuses the device that backs
the root file system. Formatting the root would also remove the application
bundles, and only a reflash restores them.

With no account record, the shells show the first-account screen (decision
0340). `create_first_user` reuses an orphan private group with the same name
and the home that belongs to the group identifier.

## Decision

Core adds `authentication::recovery`, behind the `recovery` Cargo feature of
`xila-authentication` and `xila`. Every operation requires the root user and
holds the account mutation lock.

- `reset_accounts` removes every account record. It keeps the group records
  and the homes. A new first account with the same name gets its private
  group, its identifier and its files back.
- `factory_reset` erases the personal data. It does these steps in this
  order:
  1. Empty the root home and remove every other home.
  2. Empty the directories of personal data: `/data/shared`,
     `/data/applications`, `/data/system/logs`, `/system/crashes` and
     `/configuration/applications`. A crash report holds stack memory, log
     lines and the panic message. These can contain user names, network names
     or password bytes. The reset does not erase a report that is still held in
     RAM. The device writes that report after the reset.
  3. Remove the Wi-Fi configuration (`/configuration/system/wifi`), its
     unpublished copy (`/configuration/system/.wifi-new`) and the device
     transfer marker (`/configuration/system/device_transfer_enabled`,
     decision [0347](0347-transfer-files-over-the-console.md)). Remove the
     owner files (`/configuration/system/owner-*`), see "Owner files".
  4. Remove the temporary account records in `/system/accounts`. They can hold
     password hashes.
  5. Write the seed marker with an atomic replacement.
  6. Remove the account records.
  7. Remove the group records, the `sudo` group first.

  The next boot creates the `sudo` group again, as at the first installation.
  Installed packages, package repositories, shortcuts, the time zone and the
  other system settings stay. `/temporary` stays, because the boot clears it.
  A second run finishes an interrupted reset.

  The records go last for a reason. A new account takes a free identifier. If
  the records went first, a power cut could leave the old files without their
  records. The next first account would then get the old identifier and own
  those files.

  The reset does not enter a mounted file system. The mounted file system, its
  mount point and the parent directories of the mount point stay.
  `VirtualFileSystem::is_mount_point` gives this information.
- `wait_for_request` reads the console for the line `recovery` during a boot
  window. `run_prompt` shows a minimal menu on the console: remove the
  accounts, factory reset, or continue the boot. Each operation asks for the
  word `yes`. The prompt cannot run commands, read files or log in.

The callers:

- Firmware calls `wait_for_request` (serial trigger) or reads a button held at
  reset (button trigger), then `run_prompt`, before it loads the accounts. The
  boot then continues to the first-account screen.
- The command-line shell offers `reset --factory` to root, and Settings offers
  the same action. Both ask for confirmation, call `factory_reset`, then
  restart the device. The users manager still holds the removed accounts in
  memory until the restart. Such a caller must not mount a file system during
  the reset, or must run the reset at boot. The reset checks for a mount point
  before it enters a directory, so a later mount is not protected.

### Owner files

Some system files belong to the present owner of the device, not to the
installation. Examples are a private key that identifies the device on the
network, and a marker that opens a service to the network. If such a file
stays, the previous owner can imitate the device, or the next owner gets an
open service that the next owner did not select.

A program gives such a file a name with the prefix `owner-` in
`/configuration/system`. The reset removes each file with this prefix. A
temporary file of an atomic replacement needs the same prefix. The reset
also removes a directory with this prefix and its content, so that a wrong entry
cannot stop the reset. Core does not know the programs, so a new program needs
no change in Core.

A prefix uses no more storage. A separate directory uses two LittleFS blocks,
which are 8 KiB on most boards. A list of names in Core needs a change for
each program, and a program that is not in the list is an error that nobody
sees. A program that registers its files at run time does not work, because the
reset can run at boot, before the programs start.

### How the feature is selected

Recovery is a Cargo feature that the board crate chooses, with the trigger.
It is not a run-time setting: the person who lost the password cannot log in
to enable it, and a setting stored in the file system gives no protection
against the same physical access. With the feature off, the module, the menu
text and the `embassy-futures` dependency are absent.

### Security model

Physical access to the device gives the power to remove the accounts, as on
phones and routers. The trigger needs the console or a button at reset, which
a remote attacker does not have. The prompt cannot read or copy files.

On a device without flash encryption, the prompt gives no more than the person
can already get by reading the flash memory or the microSD card. On a device
with flash encryption, this is not true. Reading the flash memory gives only
encrypted data, but `reset_accounts` lets the person create an account that
reads the old files. Such a device must leave the feature off, unless the
owner accepts this.

Without flash encryption, nothing protects the user files from a person with
physical access. Xila does not encrypt storage ([Core #1097](https://github.com/xila-project/core/issues/1097)).
`reset_accounts` keeps the files on purpose, so a person who recovers the
device can read them. LittleFS removes a file by updating its metadata. The
data blocks of a factory reset stay on the flash memory until the file system
reuses them, so the reset is not a secure erase. The reset also keeps the
files on removable media and other mounted file systems. A new first account
can get the identifier of a removed account and own those files
([Core #1099](https://github.com/xila-project/core/issues/1099)).

A board whose console is exposed to untrusted people (for example a kiosk)
leaves the feature off, or chooses only the button trigger.

## Impact on the design priorities

- RAM: no static state. `wait_for_request` and `run_prompt` use a 32-byte line
  buffer. The tree removal keeps one path per directory level, so its memory
  follows the depth, not the number of entries. The serial trigger keeps the
  console open only during the boot window.
- Flash memory: measured on 2026-12-07 with the Core size probe (decision
  0344), linked for `thumbv7em-none-eabihf` with Rust 1.100.0, with and without
  calls to `wait_for_request` and `run_prompt`. Without the feature, the
  sections are the same as on Core `main` at `223edeeb`: 182,748 bytes of
  `.text` and 5,336 bytes of `.rodata`. With the calls, `.text` is 200,156
  bytes (17,408 more) and `.rodata` is 9,368 bytes (4,032 more). `.bss` grows
  by 16 bytes, the account mutation lock that account changes already use. These
  numbers are an upper bound. The probe changes no account and removes no file,
  so they include Core code that a firmware already links. The cost in a board
  image is measured in the Platforms pull request. The size of the
  `xila-authentication` archive does not show this cost, because the calling
  crate compiles the async functions.
- CPU time: the serial trigger delays every boot by its window. Boards choose
  the window, or the button trigger, which costs one pin read.
- Security and stability: see the security model. After an interrupted factory
  reset, the next boot reaches the login or the first-account screen. No
  account is absent while its files stay. A test cuts the power at every
  LittleFS write of a reset.
- Maintainability: one implementation of the menu and the operations for every
  board. Only the trigger is board code.

## Alternatives that were rejected

- Format the root file system. It removes the application bundles, so the
  device needs a reflash anyway.
- Keep a second, read-only copy of the image to restore. It doubles the flash
  memory of the file system.
- A recovery prompt in each board. The menu and the operations are the same
  on every board.
- A run-time setting that enables recovery. See "How the feature is selected".
- Remove the private groups in `reset_accounts`. A new account with the same
  name would get another identifier and lose access to its home.

## Consequences

- Applications adds `reset --factory` and the Settings entry behind a feature
  that enables `xila/recovery`.
- Platforms wires the serial trigger and the button trigger in the board crates.
- The Wi-Fi configuration paths are owned by the Espressif driver. A new system
  file that stores a secret or opens a service uses the prefix `owner-`. Any
  other new place that stores secrets or personal data must be added to
  `factory_reset`.
- The device transfer of decision
  [0347](0347-transfer-files-over-the-console.md) uses the marker
  `/configuration/system/device_transfer_enabled`. `factory_reset` removes it,
  so that the next owner does not get an enabled transfer responder.
- Reuse the account management operations of
  [Core #1024](https://github.com/xila-project/core/issues/1024) when they land.

## Hardware test plan

Run by the maintainer. Agents never flash boards.

1. Build the board with `recovery` and its trigger. Flash it. Create the first
   account `alice` with a password and write a file in `/users/alice`.
2. Serial trigger: reset the board and type `recovery` and Enter during the
   window. Expect the menu. Choose `3`. Expect a normal boot and the login.
3. Reset, open the menu, choose `1`, answer `no`. Expect `Cancelled.` and the
   menu again. Choose `1`, answer `yes`. Expect the first-account screen.
   Create `alice` again with a new password. Expect the file in
   `/users/alice` to be readable.
4. Open the menu, choose `2`, answer `yes`. Expect the first-account screen,
   no `/users/alice`, no saved Wi-Fi network, and the applications still
   installed.
5. Button trigger: hold the board button, reset, release. Expect the menu.
   Reset without the button. Expect no menu and no boot delay.
6. Cut the power during step 4 (unplug while the reset runs). Expect the next
   boot to reach the login or the first-account screen. Run step 4 again and
   expect it to complete.
7. As root in the command-line shell, run `reset --factory`, answer `yes`.
   Expect a restart to the first-account screen.
