# 0467. Limit coroutine stacks with the stack limit register

- Status: Accepted
- Source: [Core #1287](https://github.com/xila-project/core/issues/1287)
- Date: 2026-12-27
- Crates: xila-stackful
- Review trigger: A second processor gets a stack limit, or a coroutine on ARMv8-M Mainline runs on `PSP`.

## Context

ARMv8-M Mainline has the register `MSPLIM`. The processor reports the fault `STKOF` when the main stack pointer goes below it. `cortex-m-rt` can set it to the end of the main stack. Coroutine stacks are heap blocks below the main stack. With this limit, the first switch to a coroutine is a fault ([Platforms #483](https://github.com/xila-project/platforms/issues/483)).

The painted guard of 64 bytes finds an overflow only at the next switch, after the damage. It misses a frame that is larger than the guard.

## Decision

The driver of `xila-stackful` moves the limit with each switch, on ARMv8-M Mainline only:

1. Before a switch it lowers the limit to the lower limit of the two stacks.
2. After the switch it sets the exact limit of the stack that runs.

An interrupt between the change of the limit and the change of the stack pointer thus finds a limit that is valid for both stacks. The driver restores the limit that it read before the switch. It needs no registration, and it is correct for nested coroutines, for each core and for a platform without a limit.

`src/limit.rs` has two functions: `lower(limit) -> previous` and `set(limit)`. They are the only interface to the processor. This change has no code for another processor. Two others need more than these calls:

- A region of a memory protection unit over the painted guard. The driver reads the guard before it calls `lower` in the suspension and at the end of a coroutine, so `lower` must then come before `check_guard`.
- The monitor `ASSIST_DEBUG` of the ESP32-S3. It has a lower and an upper bound, so one address is not sufficient.

The entry of a coroutine runs in a function that the compiler does not inline. Without this, the compiler can allocate the frame of the entry before the driver sets the limit.

There is no Cargo feature. On ARMv8-M Mainline a platform that sets `MSPLIM` cannot run a coroutine without this code. An image without coroutines does not link it. The build script selects it from the target, so other targets have the same instructions and the same sizes as before.

## Alternatives that were rejected

- Two callbacks that a platform driver registers, called before and after each switch, behind a Cargo feature. The driver of the platform kept the main limit and wrote the register. It passed the same tests, but it cost more. Both images of the Pico 2 W had the same base:

  | | Two callbacks | This decision |
  | --- | --- | --- |
  | Lines of code in Core, without tests and documentation | 365 | 80 |
  | Lines of the driver in Platforms | 364 | 0 |
  | Flash memory of the Pico 2 W image, which only links the suspension | +352 bytes | +32 bytes |
  | Static RAM of the Pico 2 W image | +16 bytes | 0 |
  | RAM for each coroutine | +8 bytes | +4 bytes |
  | Instructions for each suspend and resume (2082 without a limit) | +104 | +19 |

- `MSPLIM = 0` while coroutines run. The main stack then has no limit either, and an overflow of a coroutine writes over the heap.
- Coroutines on `PSP` with `PSPLIM`. `cortex-m-rt` and the switch of corosensei use one stack pointer. The change is larger, and nested coroutines still need a change of the limit.

## Impact on the design priorities

- RAM: 4 bytes for each coroutine on ARMv8-M Mainline.
- Flash memory: 96 bytes in the object file of `xila-stackful` for `thumbv8m.main-none-eabihf`. No change for the other targets. The image of the Pico 2 W on `main` of 2026-12-27 is also 96 bytes larger: 32 bytes in the suspension, and 64 bytes because the compiler inlines functions of other crates differently.
- Processor time: 19 instructions for each suspend and resume.
- Security and stability: an overflow stops at the limit, before it writes to the guard or to the heap below it.

## Consequences

- An overflow is a hard fault or a usage fault. The platform decides what its handler does. The handler starts with a stack pointer near the limit.
- The limit applies to changes of the stack pointer. An access through another pointer below the stack is not found.
- For a few instructions around each switch, the lower of the two limits applies. A switch out of a coroutine pushes 12 bytes there. The painted guard finds an overflow of these bytes at the next check. An interrupt handler that runs there can use more. The guard also stays for the targets without a limit.
- An interrupt puts its frame on the stack of the coroutine: 32 bytes, or 104 bytes when the coroutine used the floating-point unit. With less free space it is now a fault. Before, it wrote over the guard or the heap.
- `mise run ci:stack-limit` tests the overflows and an interrupt at each instruction of the switches, on an emulated Cortex-M33 with one core. No test ran on a board or on the second core of the RP2350.
