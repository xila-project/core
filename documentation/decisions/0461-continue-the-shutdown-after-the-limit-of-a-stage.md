# 0461. Continue the shutdown after the limit of a stage

- Status: Proposed
- Date: 2026-12-27
- Source: Recorded ([Core #1601](https://github.com/xila-project/core/issues/1601))
- Crates: `xila-lifecycle`
- Review trigger: a board has a storage operation with a time limit above 3 seconds, or a driver keeps data that it saves in more than 5 seconds.

## Context

The shutdown of [0036](0036-system-lifecycle.md) has three stages before the power action: tasks, storage and drivers. Only the task stage had a time limit, and the pipeline stopped at this limit. The storage stage waits for the namespace lock of the virtual file system, and the driver stage waits for code of the platform. When one of them did not end, the board did not power off, did not restart and did not start again.

## Decision

Each of the three stages can use `Supervisor::budget`. At the limit, the pipeline continues with the next stage. An error of a stage still stops the pipeline before the power action. The pipeline then returns the first problem, so a task that does not stop and that has an open file still gives `Timeout`. The log has each problem with the name of its stage, because the result has only the first one.

The boards give 5 seconds. This value is above the longest time limit of one storage operation in Platforms: 3 seconds for the external flash memory of the STM32F746G-DISCO. A wait of the SD card driver has a limit of about 0.75 seconds. The supervisor polls the stage before the timer, so a stage that can end after a long poll of another task still ends.

A platform that saves data in the driver stage selects a larger value: the browser needs 15 seconds for its disk.

This replaces the consequence of 0036 that an unresponsive task can prevent the shutdown, for a task without an open file.

## Alternatives that were rejected

- Stop at the limit, as for an error. The device then stays without tasks and without a shell until someone removes the power, and the removal loses the same data.
- One field for the limit of each stage. No board needs different values.
- A limit for the power action. No stage follows it.
- A limit for the opening of the power device, before the first stage. The opening waits only for the namespace lock. If the lock becomes free late, the limit loses a request that completes without it. If the lock never becomes free, a second request waits for the same lock. The services and sessions that saw the first request also ended already.

## Impact on the design priorities

Measured on 2026-12-27 for `thumbv7em-none-eabihf`, `release-embedded`, with a temporary call of `Supervisor::run` in the size probe. The driver stage was `()`, as on each board.

- Flash memory: 996 bytes more. The constant data is 348 bytes of it, most of it the texts of the errors. One function with a dynamic future in place of the generic one costs 152 bytes more.
- RAM: the future of the shutdown grows from 488 to 496 bytes. No static RAM.

## Consequences

- The three stages together can take three times the limit.
- Tasks: a task that writes directly to a block device does not prevent the shutdown. The power action can stop it between two writes.
- Storage: only the wait for the namespace lock can reach the limit, because the commit runs in one poll. Nothing is then frozen, flushed or unmounted. The data that an open file did not flush is lost. LittleFS keeps each file that was closed or flushed, and an operation that the power action cuts has its old or its new state.
- Drivers: a driver that did not stop runs until the power action. Data that a driver keeps, for example the disk of the browser, can be lost after its last save.
- A commit that blocks in one poll has no limit from this decision. The hardware watchdog ends it, if the board has one.
- The opening of the power device has no limit. It waits until the namespace lock is free.
