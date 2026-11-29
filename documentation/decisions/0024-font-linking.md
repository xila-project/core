# 0024. Link only the selected font variants

- Status: Accepted
- Date: 2026-10-24
- Source: Recorded ([Pull request 508](https://github.com/xila-project/core/pull/508))
- Crates: `graphics`
- Review trigger: An executable links a font outside its selected locale and fallback.

## Context

Locales need different glyph subsets. Putting every generated font into firmware would waste flash.

## Decision

Generate the font variants in the build directory. Archive each font under a separate symbol. Select the locale and fallback symbols at compile time.

## Impact on the design priorities

- RAM: not measured.
- Flash memory: not measured.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

A runtime registry would keep unused font variants in the linked image. A separate generation run for each locale would repeat build work.

## Consequences

The build can reuse the same archive across locale selections. The linked executable contains the selected font objects.

## References

- [`AGENTS.md`](../../AGENTS.md)
- [`subsystems/graphics/fonts/README.md`](../../subsystems/graphics/fonts/README.md)
- [Pull request 583](https://github.com/xila-project/core/pull/583)
