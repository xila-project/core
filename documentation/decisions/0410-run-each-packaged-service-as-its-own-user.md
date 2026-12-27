# 0410. Run each packaged service as its own user

- Status: Proposed
- Date: 2026-12-24
- Source: Recorded ([Core #1304](https://github.com/xila-project/core/issues/1304))
- Crates: `xila-services`, `xila-users`, `xila-task`, `xila-executable`, `xila-network`
- Changed: 2026-12-26, a service only reads an interface node (decision [0421](0421-store-network-configuration.md))
- Review trigger: A service needs a device that only root can open, or a service must change a network interface.

## Context

The supervisor ran each service of `/system/services` as root (decision
[0381](0381-start-packaged-services-from-one-file-each.md)). An error in a gateway then
gave each file and device to the sender of its data. Two rules prevented another identity:
a launch with an identity failed for each registered file format, and the WebAssembly
runtime starts no guest in a task with a granted identity (decision
[0057](0057-granted-task-identity.md)).

## Decision

**Identity.** Each package with services has one user and one private group with the same
number, from 60001 to 64999. No account and no group record can use these numbers. The
user has no account record, so nobody can log in as it, and `sudo` refuses it. No key of
the service file asks for root.

**Storage.** The owner of the home `/users/service.<package>` is the record of the user.
The supervisor creates this directory with mode 0700 before the first start. Only root can
create, remove or give away an entry of `/users`, so no other user can change an identity.
The name of an account has no period, so no account has such a home. The supervisor
refuses a home that is not a directory or whose owner is not in the range. A new package
gets the number after the largest one that owns an entry of `/users`. If the home gives no
user, the supervisor logs and ignores the service until the next boot, also with the
policy `always` (decision [0406](0406-restart-an-always-service-without-a-limit.md)).

**Package.** The name of the file gives the package: the part of
`<package>.<service>.json` before the last period. The services of one package have one
publisher and share their data. The file `sensor.json` of an administrator gets the home
`/users/service.sensor`.

**Launch.** Mounted executables, which include the WebAssembly runtime, already apply
`Launch::with_identity`. A format handler can now state that it applies the identity of a
service, and the native image loader does. `sudo` with an image still fails.
`grant_identity` sets no mark for a service, because a service has fewer rights than its
supervisor. A mark that is already there stays.

**Network.** A native service gets the rights of its service file (decision
[0224](0224-deny-network-access-unless-a-launch-grants-it.md)). The right `connect` also
adds the user to the group `network.clients` (60000), which now owns the TCP client device
(decision [0399](0399-add-a-tcp-client-device.md)). So a WebAssembly service can open it.
The membership applies to all the services of the package.

| Resource | Access of a service |
| --- | --- |
| Its home, also the home capability of a native image | Read and write |
| Bundles, programs and other files that all users can read | Read |
| `/data/shared`, `/temporary` | Create files, remove its own |
| Device nodes with the default mode: buses and sensors | Read and write |
| Network devices, for example the HTTP, HTTPS, MQTT and TCP clients | Only with `connect` (decision [0429](0429-refuse-the-network-devices-to-services-without-the-right.md)) |
| Network interfaces, `/devices/network/<name>` | Read the state only, and only with `connect`. The nodes have the mode 0664 and the group `sudo` |
| Accounts, Wi-Fi passwords, service files, other homes, power device | None |

**Installation, update and removal.** The manifest and the service file get no new field.
The installer shows the home (`services::home`), the program and the network rights. An
update keeps the package identifier, so it keeps the user and the data. A removal keeps
the home, as for an account, so the number stays in use. To delete the data, delete the
files of the user in `/data/shared` first and the home last, because this frees the
number. The start of the board clears `/temporary`.

## Impact on the design priorities

- RAM: no static RAM. Each package adds 99 bytes plus three times the length of
  its identifier, so 153 bytes for `dev.example.sensor`. The group
  `network.clients` adds 51 bytes one time. These numbers are calculated for a
  32-bit target, without the overhead of the allocator. The entry of a service
  stays within 44 bytes (checked at compile time).
- Flash memory: see the size probe of the pull request.
- Storage: one directory for each package, two blocks of LittleFS.
- CPU time: at the start of the board, one metadata read for each service, and
  one for each entry of `/users` for a new package.
- Security and stability: see the table and the limits below. No recovery code.

## Alternatives that were rejected

- One user for all the services: each package could change the files of the others.
- A hash of the package identifier: two packages can get the same number.
- A number that the installer writes in the service file: it needs one more record
  for the removed packages, and an administrator must find a free number.
- An account record for each package: the reset of the accounts removes the records
  and keeps the files, so another package could get the number.

## Consequences

These limits stay:

- Native code has no memory protection (decision [0048](0048-native-trust.md)).
  The user stops errors, not a hostile native program. For that, only the
  signature and the approval of the administrator help. A WebAssembly guest also
  stays in its sandbox.
- A service has no limit for its storage, memory or processor time.
- If root removes a home before the shared files of its user, a later package can
  get the number and these files.
- After a removal, an archive of another publisher with the same package identifier
  gets the data that stayed. The installer must show this.
