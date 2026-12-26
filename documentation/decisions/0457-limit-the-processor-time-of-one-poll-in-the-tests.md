# 0457. Limit the processor time of one poll in the tests

- Status: Accepted
- Date: 2026-12-26
- Source: Recorded ([Core #1599](https://github.com/xila-project/core/pull/1599))
- Crates: `xila-task`, `xila-task-macros`
- Review trigger: a correct change fails because of the limit two times, or a long poll reaches a board although a test runs it.

## Context

All tasks of an executor run in turns ([0012](0012-cooperative-task-runtime.md)). A poll that does too much work, or that waits without `Pending`, stops each other task. The tests did not see such polls: they only became slower. The watchdog ([0351](0351-supervise-executors-with-a-hardware-watchdog.md)) finds them only on a board, and resets it.

## Decision

`#[task::test]` fails when one poll of a task uses more processor time of its thread (`CLOCK_THREAD_CPUTIME_ID`) than `DEFAULT_POLL_LIMIT`. `Manager::spawn` and `Manager::spawn_on` measure each task in a build with the `test_harness` feature. A test can set a higher limit with `raise_poll_limit`, which needs a reason. The message of a failure shows this reason.

The limit is 500 ms. The main test run of the workspace gave these numbers on 2026-12-26 (commit `771c69b5`, shared runner, no optimization, 378 tests, 18,546 polls):

| Processor time of one poll | Polls |
|---|---|
| Below 1 ms | 15,614 |
| 1 ms to 33 ms | 2,547 |
| 33 ms to 131 ms | 383 |
| 143 ms | 1 |
| 1,048 ms | 1 |

This run did not include the power-cut tests of `xila-authentication`, the tests of optional features and the coverage build. Nobody had measured them before, also not on a development computer. The jobs `Host` and `Host coverage` now print the longest polls of each run. The first run with this report (commit `3d0c67eb`) gave these values. They do not include the tests of the limit itself:

| Test | `Host` | `Host coverage` |
|---|---|---|
| File browser on 500 entries | 239 ms | 437 ms |
| First write of a file after a truncation | 73 ms | 308 ms |
| Controls of the file browser | 172 ms | 100 ms |
| Removal of deep temporary directories | 108 ms | 88 ms |
| Longest power-cut test of `xila-authentication` | Not reached | 30 ms |
| TLS connections (optional feature) | 1,051 ms | Not in this job |

The TLS test made a 2,048-bit RSA key and several connections in one poll. On a development computer, one key needs 364 ms to 1,126 ms without optimization (eight keys). This time is random, so a higher limit gives random failures. The test now makes the key in another thread and yields after each connection. Its longest poll then needs 56 ms to 61 ms (three runs). The client itself works for 40 ms without a pause in this build, see [Core #1617](https://github.com/xila-project/core/issues/1617).

The limit is 3.5 times the second longest poll. This distance is for a busy runner and for the coverage build. There it is 1.6 times the longest poll with the default limit. The longest poll was one test that opened 54 file browsers without `await`. The test now yields after each browser. On a development computer, its longest poll then needed 419 ms to 475 ms (four runs): one browser on a directory of 500 entries ([Core #1603](https://github.com/xila-project/core/issues/1603)). This is too near to the limit, so this test has a limit of 1 s.

A poll that never ends does not reach the check. `.config/nextest.toml` stops a test after 5 minutes. The longest test needed 39 s.

## Alternatives that were rejected

- The wall-clock time. It also finds a poll that sleeps, but each other process of a shared runner adds to it.
- The number of bytes that one poll reads and writes in storage. It is the same on each computer, but it finds only storage work. Most faults of this type were waits and calculations.
- A lint only. A lint finds a call that waits, but not a long calculation. [Core #1601](https://github.com/xila-project/core/issues/1601) proposes one as an addition.

## Impact on the design priorities

- RAM and flash memory: no code and no data in a firmware, because only development dependencies and programs of a computer enable `test_harness`.
- CPU time: two system calls for each poll in the tests. None in a firmware.
- Maintainability: one wrapper around the future of a task, and one check at the end of a test.

## Consequences

- The value is for the test computer. The ratio to a board is different for each type of work, so a poll below the limit can still be too long on a board.
- The limit does not find a poll that sleeps, that waits for an erase of flash memory, or that never ends.
- `task::block_on` is a busy loop. A wait for another thread in it counts completely.
- The limit finds only large faults. For example, the 2,000 rounds of the password derivation are below it, because the test build optimizes this crate.
- `cargo test` runs the tests of one binary in one process. A task that a plain `#[test]` starts at the same time can then count for another test. The same applies to a poll of `new_thread_executor` that starts in an earlier test, because this executor does not stop. The message names the function that made the task. `cargo nextest` uses one process for each test.
- Applications and Platforms get the limit when they update the Core commit in their lock files.
