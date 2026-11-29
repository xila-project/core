# 0304. Use caller-owned bounded audio queues

- Status: Accepted
- Date: 2026-10-17
- Source: Recorded ([Core #407](https://github.com/xila-project/core/pull/407))
- Crates: `xila-audio`
- Review trigger: A supported target cannot fit the configured queues or loses blocks at its required playback rate.

## Context

Several applications can play audio at the same time. A slow output must not
stall other outputs or increase queue storage. Binding the C++ audio library was
not possible: its license (GPL-3.0) is incompatible with Core's GPL-2.0-only
license, and a C translation would still be a derivative work (Core #124).

## Decision

Place fixed-capacity application and output queues in a caller-owned `AudioSystem`. Pin it before use. Mix once per block into the fixed stereo floating-point format. Drop the incoming block for an output when its queue is full.

## Impact on the design priorities

On the measured 64-bit host (x86_64 debug layout, documented in the audio library README and its system test), the default system uses 14,544 bytes, including 14,336 bytes of queues. Default queue storage is 14 KiB and steady-state core operations allocate no memory (Core #407, 2026-10-17). It uses eight bytes of stack for one scratch audio frame. Flash memory was not measured. The default mix makes at most 1,024 source sample additions per block. Output backpressure stays local to each output.

## Alternatives that were rejected

Wait for every output or grow its queue when it falls behind. Those choices couple output timing or make memory use depend on the consumer.

## Consequences

Callers choose memory capacity at build time. A slow output preserves queued samples and counts dropped blocks. Core can test the same mixer without audio hardware.

## References

- [Bounded audio queues](https://github.com/xila-project/core/pull/407)
- [Licensing blocker for the C++ audio library](https://github.com/xila-project/core/issues/124)
- [Audio storage and scheduling](../../libraries/audio/README.md)
- [Deterministic headless audio tests](https://github.com/xila-project/core/pull/515)
