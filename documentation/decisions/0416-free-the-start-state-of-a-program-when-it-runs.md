# 0416. Free the start state of a program when it runs

- Status: Proposed
- Date: 2026-12-25
- Source: Recorded ([Core #1353](https://github.com/xila-project/core/issues/1353))
- Crates: `xila-executable`
- Related: [0368. Launch an executable with one future](0368-launch-an-executable-with-one-future.md)
- Review trigger: The start of a program fails for lack of one block on a board, or the compiler frees a captured value when an async block moves it.

## Context

The task of a program held 672 bytes besides the future of the program. The task
needs only a few bytes while the program runs. The other bytes were the start
state: the standard streams (272 bytes), the arguments, the environment, the
identity and the entry function.

The state was there two times. The task manager keeps the spawn closure in the
block of the task, and the body of the closure keeps its captured values. A
captured value keeps its place until the block is freed, also after a move. The
cost occurred for each running program that is built into the firmware, on each
board. The change does not apply to separate ELF programs: the native loader
starts them with its own closure, which does not hold the standard streams.

[0368](0368-launch-an-executable-with-one-future.md) rejected a box for the
standard streams, because it adds one allocation for each launch. That record
examined the state of the launcher, not the state that each running program
keeps.

## Decision

- `execute_inner_body` moves the start state to one heap block before it creates
  the task. The spawn closure captures only the pointer.
- The task applies the identity, the user and the environment, then frees the
  block and creates the future of the program.
- The allocation of the block can fail. The launch then returns
  `io_error::Kind::OutOfMemory` and creates no task.

## Impact on the design priorities

Setup: measured on 2026-12-25 on Core `7e1d59f9` with and without this change. A
probe links the executables of Applications `38960f4` with the features of each
board (`thumbv7em-none-eabihf`, profile `release-embedded`, rustc 1.100.0). The
sizes of the states come from the debug information and from
`-Zprint-type-sizes`. No number comes from hardware or from an Xtensa build. All
values are in bytes.

| RAM | Before | After |
| --- | ---: | ---: |
| Task state of each running program that is built into the firmware | 672 | 32 |
| Launch future in the task that launches | 968 | 712 |
| Launch future, task state and start block at the start | 1,640 | 1,064 |

| Flash memory | Before | After |
| --- | ---: | ---: |
| WT32-SC01 Plus | 1,179,656 | 1,179,616 |
| Nano 33 BLE | 234,388 | 234,444 |

- RAM: 640 bytes less for each running program that is built into the firmware.
  The start block has 320 bytes and exists only during the start. The headers of
  the allocator are not in the table.
- Flash memory: 40 bytes less on the WT32-SC01 Plus and 56 bytes more on the
  Nano 33 BLE. With one running program, the total decreases by 680 and 584
  bytes.
- CPU time: one more allocation and release for each start. Time was not
  measured.
- Security and stability: the order of the start steps does not change. The new
  allocation reports a failure as an error. The allocation of the task itself
  still stops the system when it fails, as before, but it is 640 bytes smaller.

## Alternatives that were rejected

- Release the closure in `task::Manager::enqueue` for each task. It adds an
  allocation to small tasks, whose closure has only a few bytes.
- Create the future of the program in the launcher and capture only this future.
  It needs no block, but code of the program can then run before the task has its
  identity.

## Consequences

A value that the task needs only before the program starts belongs to the start
state, not to the spawn closure. A unit test limits the state of the task, and an
integration test measures the memory that a running program keeps.
