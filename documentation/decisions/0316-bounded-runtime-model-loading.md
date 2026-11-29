# 0316. Bound runtime model loading

- Status: Accepted
- Date: 2026-11-11
- Source: Recorded ([Core #606](https://github.com/xila-project/core/pull/606))
- Crates: `xila-neural-network`, `xila-drivers-neural-network`
- Review trigger: A supported engine needs stricter alignment or accepts models larger than the target can stage.

## Context

A fixed model per device node requires the platform to choose all models at boot. Applications need to load their own models with a defined memory limit.

## Decision

Use a `Loader` device node that declares the maximum model size. Stage data in
an owned `ModelBuffer` with 16-byte alignment, which permits zero-copy
FlatBuffer parsing without a second model buffer. Transfer that buffer to the
loader on an explicit load command (kind neural network, identifier `0x0A`,
request version 1, encoding 0 for TensorFlow Lite). Writes above
`maximum_model_size()` fail with a file-too-large error (Core #606, merged
2026-11-11).

## Impact on the design priorities

The staging allocation cannot grow above the backend's limit. Alignment permits direct parsing without a second model buffer. Flash memory and processor time were not measured. Each handle owns its model and releases it on close.

## Alternatives that were rejected

Require all models to be mounted at boot. That stays the option for fixed
models: the fixed-model device node is unchanged and rejects the load command.
Runtime loading through the separate loader node is allowed instead (Core #606).

## Consequences

The memory bound applies per open handle. Fixed-model and loader nodes share the inference path after loading.

## References

- [Runtime model loader](https://github.com/xila-project/core/pull/606)
- [Model-source abstraction](https://github.com/xila-project/core/issues/391)
- [Model lifetimes](../../libraries/neural_network/README.md)
- [Model loading and inference](../../drivers/neural_network/README.md)
