# Network

The `network` crate runs the network stack (smoltcp). It owns the interface manager, the sockets, the Simple Network Time Protocol (SNTP) service and the loopback interface. It mounts each interface at `/devices/network/<name>`.

## Interface controls

An interface accepts the generic controls of kind byte `b'n'` (`GET_KIND`, `SET_STATE`, `GET_IP_ADDRESS`, `ADD_ROUTE` and the others). Their payloads are the address and route types of this crate. The manager answers them from the live stack state.

## Device contracts

The portable device contracts are not in this crate. The Wi-Fi control contract is `device::wifi` in the [device layer](../../devices/README.md). A Wi-Fi driver implements it and a caller imports it from `device`. `network` does not re-export it. See [0075](../../documentation/decisions/0075-d6-network-device-contracts.md).

A driver that reports the interface kind or the link state still uses `GET_KIND`, `IS_LINK_UP` and `InterfaceKind` from this crate.
