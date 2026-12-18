# 0378. Release a GPIO line with its last descriptor

- Status: Accepted
- Date: 2026-12-18
- Source: [Issue 1254](https://github.com/xila-project/core/issues/1254)
- Crates: `drivers_peripherals`
- Review trigger: A program must keep an output level after it closes the node.

## Context

A GPIO line kept its configuration after the descriptor that configured it
closed. A program that stopped before it sent `RELEASE` left an output driven.

## Decision

The configuration belongs to the opening. `PeripheralDevice` counts the
descriptors of an opening: the original one and its duplicates. The close of the
last one calls `PeripheralHandle::end_session`, then frees the node. The GPIO
node releases its line there.

This also keeps every node of `PeripheralDevice` exclusive until the last
duplicate closes ([Issue 1265](https://github.com/xila-project/core/issues/1265)).

A program that wants a level to stay must keep a descriptor open.

## Impact on the design priorities

- RAM: each peripheral node replaces one flag with a counter and a second flag.
- Security and stability: a stopped application cannot leave a line driven.

## Alternatives that were rejected

- Release the line at the next `open`. The line stays driven between two
  programs.
- Release on the close of the original descriptor only. A duplicate would lose
  its line while it still uses it.
- Keep the configuration and require `RELEASE`. A trapped application cannot
  send it.

## References

- [Issue 384](https://github.com/xila-project/core/issues/384)
