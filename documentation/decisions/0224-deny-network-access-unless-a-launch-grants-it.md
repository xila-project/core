# 0224. Deny network access unless a launch grants it

- Status: Accepted
- Date: 2026-11-22
- Source: Recorded ([Core #831](https://github.com/xila-project/core/pull/831))
- Crates: xila-abi-application, xila-executable, xila-network
- Review trigger: Package manifests map network capabilities to launch grants without manual wiring.

## Context

The native interface already has socket and resolver calls. They need a
capability that says which process may use the network. WebAssembly applications
get no sockets. The launcher starts each native process and knows which rights
that process needs. The default-deny decision is recorded in Core #831
(2026-11-22): no process gets network rights implicitly, and deciding who gets
the network is the launcher's job.

## Decision

Deny network access by default. No process gets network rights implicitly. Add
`executable::Launch::with_network(NetworkRights)` next to `with_identity`. Grant
connect, listen and resolve separately: `NetworkRights::CONNECT`, `LISTEN`,
`RESOLVE` and `ALL`. Keep `XilaStartup.network` null unless the launch granted at
least one right and the host has a network stack (`ProcessHost::network_manager`).
Give a spawned child only the rights that the parent names in `XilaSpawn.flags`.
Zero gives the child nothing, so nothing is inherited. A right that the parent
lacks fails the spawn with PermissionDenied. Other unknown bits give
InvalidArgument. A grant has no effect on WebAssembly applications.

## Impact on the design priorities

- RAM use is not measured.
- Flash use is not measured.
- Processor time is not measured.
- A call that needs a right the process lacks fails: `socket` gives `EACCES`,
  and a lookup gives `EAI_SYSTEM` with `EACCES`.
- Deciding who gets the network stays with the launcher.
- Wildcard binds keep their address family, so a peer address always matches the
  socket's family.

## Alternatives that were rejected

Reject implicit network rights for every process. Reject inheriting the parent's
rights by default, because a child would widen silently. Defer wiring grants to
package manifest capabilities; that follow-up stays open in Core #686.

## Consequences

`XilaStartup.network` is the last field of the startup block, so images built
with a smaller block keep starting. The POSIX layer adds the socket calls and
the resolver helpers. `read`, `write`, `close`, `dup`, `poll` and `fcntl` also
work on socket descriptors. Each socket is one heap record that its duplicates
share, and the last close releases the native object.

## References

- [Sockets and getaddrinfo over a startup network capability](https://github.com/xila-project/core/pull/831)
- [Native ABI milestone 3](https://github.com/xila-project/core/issues/686)
- [Native SDK follow-ups](https://github.com/xila-project/core/issues/762)
- [Optional networking in the ABI README](https://github.com/xila-project/core/blob/9192cac4/libraries/abi/application/README.md#optional-networking-network)
- [Startup network field](https://github.com/xila-project/core/blob/9192cac4/libraries/abi/application/src/startup.rs)
