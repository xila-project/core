# 0316. Bound runtime model loading

- Status: Accepted
- Date: 2026-11-11
- Source: Recorded ([Core #606](https://github.com/xila-project/core/pull/606))
- Crates: `xila-neural-network`, `xila-drivers-neural-network`
- Review trigger: A supported engine needs stricter alignment or accepts models larger than the target can stage.

## Context

A fixed model per device node requires the platform to choose all models at boot. Applications need to load their own models with a defined memory limit.

## Decision

Use a `Loader` that declares the maximum model size. Stage data in an owned `ModelBuffer` with 16-byte alignment. Transfer that buffer to the loader on an explicit load command.

## Impact on the design priorities

The staging allocation cannot grow above the backend's limit. Alignment permits direct parsing without a second model buffer. Flash memory and processor time were not measured. Each handle owns its model and releases it on close.

## Alternatives that were rejected

Require all models to be mounted at boot. Keep that option for fixed models, but allow loading through a separate loader node.

## Consequences

The memory bound applies per open handle. Fixed-model and loader nodes share the inference path after loading.

## References

- [Model lifetimes](../../libraries/neural_network/README.md)
- [Model loading and inference](../../drivers/neural_network/README.md)
