# 0039. Use the system heap for LVGL by default

- Status: Accepted
- Date: 2026-11-13
- Source: Recorded ([Pull request 622](https://github.com/xila-project/core/pull/622))
- Crates: `graphics`, `memory`
- Review trigger: Measurements show that the shared heap cannot meet a supported target's graphics workload.

## Context

A fixed graphics pool reserves memory while other subsystems may need it. On a device with 256 KiB of RAM, such as the Arduino Nano 33 BLE, a 64 KiB reservation uses a quarter of the RAM.

## Decision

Use the system allocator for LVGL by default. Allow a fixed LVGL pool when a target explicitly configures one; the opt-in pool defaults to 64 KiB through the build configuration ([pull request 622](https://github.com/xila-project/core/pull/622), 2026-11-13).

## Impact on the design priorities

- RAM: The default reserves no fixed graphics pool. The rejected 64 KiB default would reserve a quarter of the RAM of a 256 KiB device.
- Flash memory: not measured.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

A fixed default pool reserves its full capacity for graphics.

## Consequences

The Core header defaults to the system heap on every target. The graphics README still lists an earlier split default. A board can opt into a separate pool.

## References

- [`subsystems/graphics/include/lv_conf.h`](../../subsystems/graphics/include/lv_conf.h)
- [`subsystems/graphics/README.md`](../../subsystems/graphics/README.md)
- [Commit `e0474aab`](https://github.com/xila-project/core/commit/e0474aab05eb97612719c25e984373d671b2a9ad)
