# 0008. Use the LVGL C interface through generated Rust bindings

- Status: Superseded by 0041
- Date: 2024-09-23
- Source: Recorded ([Commit `75fee609`](https://github.com/xila-project/core/commit/75fee6095ae6d35719aa8051e5afd98adb659dff))
- Crates: `graphics`
- Review trigger: A maintained binding can provide typed access to the required LVGL operations.

## Context

Core needed LVGL operations that worked with its selected headers and configuration. The earlier wrapper dependency had build problems.

## Decision

Use the generated C interface in Core graphics. Keep display integration, input integration and object management in the subsystem.

## Impact on the design priorities

- RAM: not measured.
- Flash memory: not measured.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

Continuing with the old wrapper would retain the build dependency that Core had removed.

## Consequences

Core controlled its configuration and used raw pointers for LVGL object access. The later safe bindings added typed access.

## References

- [Commit `cb09827d`](https://github.com/xila-project/core/commit/cb09827d1ea50e1ce3613e713b892cef2cd6e62e)
- [Pull request 626](https://github.com/xila-project/core/pull/626)
