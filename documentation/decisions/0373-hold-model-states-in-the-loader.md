# 0373. Hold model states in the loader

- Date: 2026-12-14
- Status: Accepted
- Issue: [Applications #512](https://github.com/xila-project/applications/issues/512)
- Related: [0313. Keep inference state in the backend](0313-backend-owned-inference-state.md), [0316. Bound runtime model loading](0316-bounded-runtime-model-loading.md)

## Context

A language model computes one token per inference. It reads the key and value
caches of the earlier positions and writes one new row into them. The caches
are graph inputs and graph outputs with the same names. The loader loaded
every model without options, and `COMPUTE` required the application to write
every input again. So an application had to read every cache output and write
it back as an input at each step. For stories260K (10 caches of 16 KiB) this
is about 330 KB of copies per token through the virtual file system.

## Decision

`LoadRequest.reserved[0]` becomes `flags`. The flag `STATES_BY_NAME` asks the
loader to hold each input and the output of the same name in one state buffer
of the execution. The state persists between the inferences of one descriptor.
Unknown flags return `InvalidArgument`. A loader without states returns
`Unsupported`. `Loader::load` receives the decoded `LoadOptions`.
`Backend::is_state_input` reports the state inputs, with the default `false`.
`COMPUTE` accepts a state input that was not written since the last inference.
A partial write of a state is still an error.

The application starts a new text at position 0. It does not need to clear a
cache: the attention mask hides the rows after the current position.

## Impact on the design priorities

- RAM: no change in Core. The backend holds each cache once, in the execution
  context it already allocates.
- Flash memory: one flag check and one method call per input in `COMPUTE`.
- CPU time: no copy of the caches between two steps.
- Security and stability: the request layout keeps its 16 bytes. A request with
  unknown flags fails.
- Maintainability: no new command.

## Alternatives that were rejected

- A `SET_STATES` command with explicit pairs of indices: more general, but one
  more command and a bounded array in the loader context.
- States for every input and output of the same name, without a flag: every
  model would change its behaviour without asking.
- No interface change: the application copies the caches through the device.
  Rejected for the CPU time and the larger execution context.
