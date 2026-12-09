# 0336. Require Xtensa configuration notes

- Status: Accepted
- Date: 2026-11-30
- Source: Recorded ([Core #928](https://github.com/xila-project/core/issues/928))
- Crates: xila-native-loader
- Review trigger: An Xtensa target uses another note format or needs absolute literals.

## Context

The Xtensa ELF machine identifier names the architecture. Images for two
different call conventions can have the same ELF header flags. A mismatch
can prevent a call between the firmware and an application from returning.

The Xtensa assembler and linker used by the SDK write one `Xtensa_Info`
note in `.xtensa.info`. The descriptor gives the literal mode and the call
ABI. The ESP32 and ESP32-S3 Rust compiler emits no note in its objects.

## Decision

- Read `.xtensa.info` before allocating the image. Require one note in the
  SDK's format with the call ABI and literal mode of the firmware.
- Declare the expected values in `libraries/native_loader/xtensa_targets.txt`.
  The loader build checks the call ABI against the compiler's target features.
  The SDK sets its compiler flags and verifies the resulting note from the
  same declaration.
- Check each Xtensa input to `link-archive`, including each archive member.
  The SDK link rule for loadable images selects the expected ABI and treats
  linker warnings as errors. The linker can write one output note after
  warning about incompatible input objects.

## Impact on the design priorities

- RAM: no heap allocation and no static RAM. The loader entry retains a
  288-byte stack frame. The Xtensa check has a 48-byte stack frame. These
  values exclude called functions.
- Flash memory: 771 additional bytes of release object text and read-only data
  on `xtensa-esp32s3-none-elf`, compared with the prior loader.
- CPU time: the check makes one pass over the section headers and reads the
  note in place. CPU time was not measured.
- Security and stability: the loader rejects a missing, malformed or
  incompatible note. The note gives no information about optional instructions.
- Maintainability: the loader build and the SDK use one target table. An SDK
  test checks that the table lists every Xtensa SDK target.

## Alternatives that were rejected

Allow an image with no note. The loader would have no evidence of its call ABI
or literal mode. Use the ELF header flags. The flags carry neither value.

## Consequences

An Xtensa image must keep its section names and its `.xtensa.info` note.
The SDK uses a compiler and runtime libraries for the ESP32-S3. Build every
external object for the same processor. An image that uses instructions
unavailable on the processor can pass the note check.

## Update 2026-12-09

The loader build no longer checks the call ABI against the compiler's target
features. The Xtensa 1.100 compiler does not report the `windowed` feature, so
`xtensa_targets.txt` is the only source of the call ABI
([Core #1174](https://github.com/xila-project/core/issues/1174)).

## References

- [Loader README](../../libraries/native_loader/README.md)
- [SDK README](../../libraries/abi/application/sdk/README.md)
