# 0421. Store the address configuration of an interface in Core

- Status: Accepted
- Source: [Core #1479](https://github.com/xila-project/core/issues/1479)
- Date: 2026-12-25
- Crate: xila-network
- Review trigger: A board needs a static IPv6 address, or a second address on one interface.

## Context and accepted decisions

A static address was lost at a restart. An industrial network often has no DHCP server.

1. Core keeps one file for each Ethernet or Wi-Fi interface, `/configuration/system/network-<name>.json`, behind the `persistent_configuration` feature.
2. The native function `Manager::save_configuration` stores the present configuration. The user of the task must be root, as for the time zone. Root writes the file.
3. The function writes a temporary file and renames it. A power loss leaves the old or the new content. It returns the error of the write.
4. The mount applies the file. A missing or damaged file enables DHCP.
5. The file holds DHCP, or one IPv4 address, one default gateway and one name server. A save does not keep other entries.
6. Core is the only owner of the address. A driver does not start DHCP on an interface whose DHCP state is off.
7. A removed address takes with it the gateways that only its network reaches. The last IPv4 address takes each IPv4 route and name server.
8. A loopback link is of the unknown kind, so it has no stored configuration.
9. A factory reset removes the files.

## Threat

A WebAssembly guest sends device controls with the user and the groups of the person who starts it. A guest that runs as a packaged service has the user of its package (decision [0410](0410-run-each-packaged-service-as-its-own-user.md)), so it can only read the state. The node of an interface has the mode 0664, the owner root and the group `sudo`. Each user can read the state of the interface. A guest can change the running address, gateway and name server only if its user is root or a member of `sudo`. A restart repairs a wrong change.

A save as a device control would let the guest make a wrong address or a hostile name server permanent. The change would stay after a restart and after the removal of the package. A device without a screen on a network without DHCP would be unreachable. A check of the user or a root-only node does not stop a guest that is root. A guest cannot call a native function.

The save stores the present values, whoever set them. A guest can change them before root saves, for example with a name server that it adds first. The caller must set or show the values immediately before the save.

## Alternatives

- A device control for the save. See the threat.
- A second section in the Wi-Fi station profile. It covers Wi-Fi only.
- Also accept a member of the `sudo` group. It is possible only in a native function. It is not necessary now.
