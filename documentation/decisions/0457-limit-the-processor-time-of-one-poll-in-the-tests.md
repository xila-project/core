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

The limit is 2.5 s. This is 3.5 times the longest poll without a higher limit in the job `Host`. A gate that fails at random costs more than it finds, and the times of a shared runner change much: the same poll needed 239 ms in one run and 704 ms in the next one. A first value of 500 ms failed for this reason in two jobs.

Longest polls on 2026-12-26, on shared runners, without the tests of the limit itself:

| Test | `Host`, first run | `Host`, second run | Coverage, first run | Coverage, second run |
|---|---|---|---|---|
| File browser on 500 entries | 239 ms | 704 ms | 437 ms | 480 ms |
| Removal of a home with long paths | Not reached | 524 ms | Not in the first 20 | Not in the first 20 |
| First write of a file after a truncation | 73 ms | 133 ms | 308 ms | 547 ms |
| Controls of the file browser | 172 ms | 330 ms | 100 ms | 104 ms |

In an earlier run of the main tests, 97.9% of 18,546 polls were below 33 ms. The job `Host` stopped at a failure in both runs above, so some optional features at its end have no values yet.

The limit does not apply in the coverage job. Its instrumented code has other times. The coverage task sets `XILA_TEST_POLL_LIMIT_OFF`. The jobs `Host` and `Host coverage` print their longest polls.

Two tests were changed, because one poll contained the work of many operations. The browser test yields after each browser. The TLS connection test yields after each connection and makes its RSA key in another thread: one key needs a random time of 364 ms to 1,126 ms without optimization (eight keys on a development computer).

A poll that never ends does not reach the check. `.config/nextest.toml` stops a test after 5 minutes. The longest test needed 39 s in the first measurement.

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
- The limit finds only large faults, such as a busy loop of some seconds. The printed list of the longest polls shows the smaller ones, but no job fails because of them. It found [Core #1603](https://github.com/xila-project/core/issues/1603) and [Core #1617](https://github.com/xila-project/core/issues/1617).
- The 2,000 rounds of the password derivation are below the limit, because the test build optimizes this crate.
- `cargo test` runs the tests of one binary in one process. A task that a plain `#[test]` starts at the same time can then count for another test. The same applies to a poll of `new_thread_executor` that starts in an earlier test, because this executor does not stop. The message names the function that made the task. `cargo nextest` uses one process for each test.
- Applications and Platforms get the limit when they update the Core commit in their lock files.
