# 0453. Add an addressable LED strip device class

- Status: Accepted
- Date: 2026-12-26
- Source: Recorded ([Issue 1291](https://github.com/xila-project/core/issues/1291))
- Crates: `device`, `peripherals`, `drivers_peripherals`
- Review trigger: A board needs dynamic strip resizing or per-pixel gamma correction.

## Context

Many boards carry an addressable LED (WS2812, SK6812 or compatible) using an 800 kHz single-wire protocol that the GPIO and PWM device classes cannot generate. Headless boards need a visible output without repeating protocol timing in applications.

## Decision

Add one node per strip at `/devices/led/<name>`, gated behind `led-strip` (off by default). Follow [0034](0034-device-layers.md) and [0060](0060-data-only-device-payloads.md).

- Kind byte `b'R'` (`0x52`), gated with `#[cfg(feature = "led-strip")]` in `device::kind`.
- `GET_INFO` (`0x00`, read) reports `version`, `led_count`, `chip_type`, `color_order`, `brightness` and `bytes_per_led`.
- `SET_BRIGHTNESS` (`0x01`, write) sets the brightness (`0..=255`) for subsequent writes and returns `InfoAbi`.
- Writes take packed logical bytes (`[R, G, B]` or `[R, G, B, W]`) for the complete strip. Any other length returns `InvalidArgument` before calling the driver. Reads return `Unsupported`. LEDs keep their last frame after close.
- The driver owns the single wire frame buffer. `LedStrip::frame` lends it, `LedStripHandle` encodes scaled wire bytes directly into it with no heap allocation, and `LedStrip::start` starts transmission without waiting on the executor.
- A transfer in progress returns `Error::Busy`, mapped to `Kind::WouldBlock`. `LedStripHandle` sets `HAS_READINESS = true`, reports `ReadyEvents::WRITE` when `LedStrip::ready` is true, and forwards `set_readiness_callback` to `notify_readiness`.
- Opening is exclusive (`ResourceBusy` for a second open) and resets brightness to the default (`DEFAULT_BRIGHTNESS = 16`).
- Brightness uses rounded integer arithmetic: `((value * brightness) + 127) / 255` (max `65152`, fits `u16`).
- At default brightness `16` (`6.3%`) on a 500 mA USB 2.0 port, one full-white RGB LED draws `60 * 16 / 255 + 1 = 4.8 mA` (60 LEDs: 286 mA); one RGBW LED draws `80 * 16 / 255 + 1 = 6.0 mA` (30 LEDs: 181 mA), leaving over 200 mA for the board. Longer strips need external 5 V.

## Impact on the design priorities

Flash and static RAM on 32-bit targets: not measured yet. With `led-strip` off, zero code, kind byte or static data is compiled. `LedStripHandle` allocates no frame buffer on the heap.

## Alternatives rejected

- `smart-leds-trait` 0.3.2: `SmartLedsWrite::write` consumes an iterator during the call and has no configuration, busy state or readiness notification, so drivers must buffer or block on the executor. A driver can still wrap a `smart-leds` driver behind `LedStrip`.
- Synchronous `LedStrip::write(&mut self, &[u8])`: forces drivers either to block the executor for the frame duration or to keep a second frame buffer.
- Generic pulse-train class: repeats timing, color reordering and current limiting in applications.
- Floating-point brightness: adds code size and cycles on targets without an FPU.

## Consequences

- `SET_BRIGHTNESS` applies to subsequent writes to avoid precision loss and a second buffer.
- Chip type, color order and LED count are fixed at mount time; `ChipType` and `ColorOrder` are exhaustive so missing variants fail to compile.
- The Espressif RMT adapter is tracked in [platforms#807](https://github.com/xila-project/platforms/issues/807).
