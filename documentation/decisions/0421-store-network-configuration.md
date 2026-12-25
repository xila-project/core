# 0421. Store the address configuration of an interface in Core

- Status: Proposed
- Source: [Core #1479](https://github.com/xila-project/core/issues/1479)
- Date: 2026-12-25
- Crate: xila-network
- Review trigger: A board needs a static IPv6 address, or a second address on one interface.

## Context and accepted decisions

A static address was lost at a restart. An industrial network often has no DHCP server.

1. Core keeps one file for each Ethernet or Wi-Fi interface, `/configuration/system/network-<name>.json`, behind the `persistent_configuration` feature.
2. `SAVE_CONFIGURATION` takes the present configuration. An application needs no access to the file. Only root can write it.
3. The interface runner writes a temporary file and renames it. A power loss leaves the old or the new content. `GET_SAVE_RESULT` returns the result.
4. The mount applies the file. A missing or damaged file enables DHCP.
5. The file holds DHCP, or one IPv4 address, one default gateway and one name server. A save does not keep other entries.
6. Core is the only owner of the address. A driver does not start DHCP on an interface whose DHCP state is off.
7. A removed address takes with it the gateways that only its network reaches. The last IPv4 address takes the IPv4 name servers.
8. A loopback link is of the unknown kind, so it has no stored configuration.

## Who can save

A device control has no identity of the caller. `SAVE_CONFIGURATION` needs the interface open for writing, and each user can open it so today. The same user can already change the running address, gateway and name server. The save makes such a change last over a restart. A node that only root can write would stop the Settings application of a normal user.

## Alternatives

- A library function that checks that the caller is root. Settings does not run as root.
- A second section in the Wi-Fi station profile. It covers Wi-Fi only.
- One command that waits for the write. A control keeps no state for one caller, so a second command reads the result.
