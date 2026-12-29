# 0042. Use process-scoped LVGL handles

- Status: Accepted
- Date: 2026-11-15
- Source: Recorded ([Pull request 627](https://github.com/xila-project/core/pull/627))
- Crates: `graphics`
- Review trigger: The per-object RAM cost or stale-handle risk prevents a supported workload.

## Context

Applications need persistent object identifiers across graphics calls. An object pointer can become invalid when LVGL deletes a parent and its children.

## Decision

Supersedes 0040.

Keep the handle identifier in LVGL's object ID field. Validate it against the caller's sorted live-handle table and the LVGL handle registry. Remove ownership and borrowed resources through the free observer.

## Impact on the design priorities

- RAM: On 32-bit targets, a process stores four bytes per handle. The registry uses eight bytes per slot, plus a four-byte object ID field. On Cortex-M4F the LVGL object grows from 48 to 52 bytes for the ID field ([pull request 626](https://github.com/xila-project/core/pull/626), 2026-11-13). The previous Wasm host spent about 200 bytes and three allocations per object.
- Flash memory: not measured.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

A raw pointer gives no process membership check. A whole-tree lookup can cross process boundaries. An owner tag in the handle reduced its generation range from 65,536 to 4,096 slot reuses ([pull request 627](https://github.com/xila-project/core/pull/627), 2026-11-15; 0040).

## Consequences

The merged code uses a growable registry and a sorted array per process. The merged implementation differs from the earlier proposal for a counter and an exact-size pointer table.

## References

- [Pull request 626](https://github.com/xila-project/core/pull/626)
- [Pull request 658](https://github.com/xila-project/core/pull/658)
- [Pull request 783](https://github.com/xila-project/core/pull/783)
- [`subsystems/graphics/README.md`](../../subsystems/graphics/README.md)
- [`subsystems/graphics/src/call/state.rs`](../../subsystems/graphics/src/call/state.rs)
- 0040. Encode the client owner in graphics handles (superseded by 0042; see the index)
