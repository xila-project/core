# 0429. Refuse the network devices to services without the right

- Status: Accepted
- Date: 2026-12-25
- Source: Recorded ([Applications #693](https://github.com/xila-project/applications/issues/693))
- Crates: `xila-users`, `xila-virtual-file-system`
- Review trigger: The accounts need an access policy for the network, or a service needs a network device without the right `connect`.

## Context

A service has the network rights of its service file (decision
[0224](0224-deny-network-access-unless-a-launch-grants-it.md)). These rights
apply to the sockets of a native program. The HTTP, HTTPS and MQTT clients are
devices that each user can open, so a service without a right could use them
(decision [0410](0410-run-each-packaged-service-as-its-own-user.md)). An
administrator who reads `network rights: none` expects that the service has no
network.

The applications of the accounts, for example Weather, need the same devices.
The mode of a file has one class for all the other users, so a stricter mode
also stops these applications.

## Decision

The directory `/devices/network` belongs to root and to the group
`OFFLINE_SERVICES` (65000), with the mode 0705. The virtual file system uses the
class of the group for a member, also when the other users have more permissions.
A member therefore cannot reach any entry of this directory.

The members are the packaged services that are not in `network.clients`, thus the
packages without the right `connect`. The group has no record.
`users::Manager::is_in_group` computes the answer from the number of the user and
from `network.clients`. So the answer is correct for each order of the services
of a package, and no code adds or removes a member.

`create_default_hierarchy` sets the mode and the group at the start. It writes
only if they are different.

## Impact on the design priorities

- RAM: none. The group has no record.
- Flash memory: see the size probe of the pull request.
- CPU time: one comparison for each check of a group, and one metadata read at
  the start of the board. The first start writes the metadata one time.
- Security and stability: a service without `connect` cannot use the network,
  also as a WebAssembly program. A native program has no memory protection
  (decision [0048](0048-native-trust.md)), so this stops its errors only.
- Maintainability: one rule for each network device that a board mounts in this
  directory before the services start.

## Alternatives that were rejected

- A check of the rights of the launch when a program opens a device. It needs the
  rights in each task and a list of the network devices in the virtual file system.
- A group with a record for the services without the right. A package can start a
  service without the right first and one with the right later, so the supervisor
  must also remove members.
- An access list for each file. It needs storage and code for one rule.
- The group and the mode on each device. Each board must then set them, and a
  device that a board forgets is open.

## Consequences

- A service that uses the HTTP, HTTPS or MQTT client must declare `connect`, and
  its manifest `network.connect`. The sensor node of Applications changes with
  this decision.
- A service with only `listen` or `resolve` cannot read the state of an interface
  in `/devices/network`.
- `connect` still applies to all the services of a package.
- A change of the rights of a package applies at the next start of the services.
- `ls` shows the number 65000 for the group of the directory.
