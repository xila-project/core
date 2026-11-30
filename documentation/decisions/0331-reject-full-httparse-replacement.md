# 0331. Reject the full httparse parser replacement

- Status: Rejected
- Date: 2026-11-29
- Source: Recorded ([Measured review](https://github.com/xila-project/platforms/pull/271#issuecomment-7247869953))
- Crates: `xila_http`
- Review trigger: Measurements show that the shared parser fits the RAM and flash budgets of the 32-bit targets.

## Context

The proposed parser replacement consolidated request parsing and response
inspection. Core already used `httparse` for response framing. The measured
review of 2026-11-29 rejected the replacement (Platforms #271, comment
7247869953; Core #944 merged 2026-11-29 keeps only the response builder
removal).

## Decision

Keep the existing request parser and response inspection. Keep only the unused response builder removal in the replacement branch.

## Impact on the design priorities

The full change added about 1.3 to 1.7 KB of flash memory on the measured 32-bit targets (Cortex-M, RISC-V, Xtensa, WebAssembly) and about 0.5 KB of stack per request head, plus a heap copy, for about 150 fewer lines. The message of commit `404c2643` records a further 1.1 KB of stack use in the rejected response parser, which copied the 512-byte header array twice. The commit removes the unused response builder. The project ranks RAM and flash memory above code size, so the cost is higher than the gain (Platforms #271, comment 7247869953, 2026-11-29). Processor time was not measured.

## Alternatives that were rejected

Use `httparse` for request heads and response inspection. The per-request header array and extra copy increased memory use.

## Consequences

The merged Core code keeps the existing parser paths. The response builder removal is a separate change on the pull request branch.

## References

- [Measured review comment](https://github.com/xila-project/platforms/pull/271#issuecomment-7247869953)
- [Parser proposal under review](https://github.com/xila-project/platforms/pull/271)
- [Core parser proposal](https://github.com/xila-project/core/pull/944)
- [Response builder removal](https://github.com/xila-project/core/commit/404c2643ce7e391ffe6131930c511aff78375382)
