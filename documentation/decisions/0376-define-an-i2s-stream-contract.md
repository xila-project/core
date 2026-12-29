# 0376. Define an I2S stream contract that lends DMA buffers

- Date: 2026-12-15
- Status: Accepted
- Issue: [Core #1071](https://github.com/xila-project/core/issues/1071)
- Related: [0312. Reuse embedded peripheral traits](0312-reuse-embedded-peripheral-traits.md), [0034. Separate device contracts from hardware traits and adapters](0034-device-layers.md), [0304. Use caller-owned bounded audio queues](0304-caller-owned-audio-queues.md)
- Review trigger: the audio mixer output moves onto the I2S lower half and needs an operation that this contract cannot express, or a board needs PDM

## Context

Boards with an I2S codec or amplifier need a raw sample stream: a codec that
records, a second amplifier, a test signal. Record 0312 reuses the
`embedded-hal` traits, but `embedded-hal` 1.0 has no I2S trait. The only I2S
code was the speaker driver of the WT32-SC01 Plus in Platforms. It sends the
output of the audio mixer (`/devices/audio/playback`) and owns its DMA ring.

I2S is a continuous stream with DMA buffers. A copy of each sample block
through an intermediate buffer costs RAM and processor time, and Xila must
run with 256 KB of RAM.

## Decision

Add the I2S class in the usual layers (record 0034), behind the `i2s` Cargo
feature of `xila-device`, `xila-peripherals` and `xila-drivers-peripherals`:

- `device::i2s` holds the kind `b'I'`, the control commands and their
  versioned payloads: capabilities, configuration (standard, role, sample
  rate, sample width, slot width, channels and directions), start, stop and
  status with the underrun and overrun counters.
- `peripherals::i2s::I2sController` is the Xila-owned lower half.
  `write_with` and `read_with` lend the free transmit space and the received
  samples of the controller buffer, usually DMA memory, one contiguous region
  at a time. A producer writes samples directly into DMA memory. The VFS node
  copies once, from the caller buffer into DMA memory. Buffers exist only
  between start and stop. A readiness callback signals free space and new
  samples.
- `drivers_peripherals::i2s` mounts a controller at `/devices/i2s/<name>`.

A DMA controller sends samples in transfer blocks of a fixed size, one
descriptor each. The contract allows what such hardware does: the controller
holds accepted samples until their block is full, it can wait for more than
one full block before the first transfer, and it can discard a partly filled
block at an underrun or at stop. The contract has no drain operation
([Core #1295](https://github.com/xila-project/core/issues/1295)). A producer
that needs its last samples on the wire writes whole frames of silence after
them, at least one buffer in total (rounded up to whole frames), as the mixer
output adapter of Core #1264 plans to do. A drain operation
needs code in every lower half and a test of the end of the queue on
hardware, and no application needs it yet.

A lent region can end in the middle of a frame, because the buffer size need
not be a multiple of the frame size. A producer splits such a frame across
two regions. A rule that each region holds whole frames would force each
lower half to size its DMA ring for each frame size.

The audio mixer stays a separate device. Its output will run on the I2S lower
half: a generic mixer output adapter encodes each mixed block through
`write_with`, and Platforms keeps one I2S DMA driver for each chip. This move
changes the speaker driver of record 0060 in Platforms and needs a test on
hardware, so it is follow-up work ([Core #1264](https://github.com/xila-project/core/issues/1264)). Until then, a board gives each I2S
controller to the speaker or to an I2S node, not to both.

## Impact on the design priorities

- RAM: the node holds the controller only. The controller reserves its
  buffers at start and frees them at stop and at close. On the WT32-SC01
  Plus, the feature with the Espressif adapter adds 248 bytes of static RAM,
  and a started stream reserves 4,080 bytes of DMA memory (a 4,032-byte
  buffer and four 12-byte descriptors).
- Flash memory: with the feature off, no code. On the WT32-SC01 Plus, the
  feature with the Espressif adapter adds about 20 KB to the application
  image (measured on 2026-12-18, table in xila-project/platforms#534).
- CPU time: one copy for each sample through the VFS, none for a producer
  that uses `write_with`.
- Security and stability: reads and writes transfer whole frames only, and
  the configuration cannot change while a direction runs.
- Maintainability: one contract for every target. The mixer output and the
  raw node will share the DMA code of each chip.

## Alternatives that were rejected

- Keep the I2S node and the speaker as independent drivers for good. Each chip
  then has two DMA drivers for the same peripheral.
- Let the mixer open the I2S node through the VFS. This adds a copy and a VFS
  call for each block, and the mixer then competes with applications for the
  exclusive opening of the node.
- A trait with `write(&[u8])` and `read(&mut [u8])` only. A producer such as
  the mixer then needs an intermediate buffer for each block.

## Consequences

- Platforms implements `I2sController` for each chip and mounts it with the
  `mount` method of `I2sHandle`.
- `PeripheralHandle` gets `end_session` and `HAS_SESSION_END`, so a node can
  free resources when its opening closes. Other handles get no code for it.
  When another operation holds the handle at that moment, the device calls
  `end_session` after that operation releases the handle
  ([Core #1296](https://github.com/xila-project/core/issues/1296)).
- PDM and codec register setup stay out of the class. A codec driver is a
  separate device on the I2C class.
