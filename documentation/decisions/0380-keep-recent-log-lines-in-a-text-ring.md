# 0380. Keep recent log lines in a text ring

- Date: 2026-12-18
- Status: Accepted
- Issue: [Core #840](https://github.com/xila-project/core/issues/840)
- Related: [0058. Use explicit log levels and an ordered filter](0058-log-levels.md), [0068. Capture crash reports without allocating](0068-retained-crash-report.md)

## Context

A message that the console drops or that nobody watches is lost. A crash report
has no log part. Each console logger holds its own fixed level.

Xila runs on boards with 256 KiB of RAM. A panic handler must be able to read
the recent lines.

## Decision

The `ring_buffer` feature of the log subsystem keeps the recent lines in a byte
ring that the firmware owns. The firmware chooses the size, a power of two of at
least 256 bytes, and gives a clock function.

- The ring holds formatted text, one line for each record:
  `[12.345] warning target: message`. A line has at most 192 bytes. ASCII
  control characters except the tab become spaces. The C1 control characters
  (U+0080 to U+009F) stay as they are.
- Writers copy a line into the ring inside a critical section. The oldest whole
  lines go first.
- The panic handler reads without a lock. A generation counter is odd while a
  writer changes the ring. The snapshot gives nothing if the counter is odd or
  changes during the copy.
- The console and the ring each have one run-time level. The console level
  starts at the most verbose level that the installed logger accepts. The ring
  level starts at `information`. The maximum level of the `log` crate is the
  more verbose of the two.
- `/devices/log`, in `drivers_core`, gives each open its own position. Zero
  bytes mean that the reader has every line. A reader that follows the log reads
  again later.
- `root` can read the node and control it. The `sudo` group can read it.

The node is in `drivers_core` because `shared` and `file_system` depend on the
log subsystem, so the subsystem cannot depend on them.

## Impact on the design priorities

Measured on 2026-12-18 with `mise run size:probe -- --log-ring`: Rust 1.100.0,
target `thumbv7em-none-eabihf`, profile `release-embedded`, a ring of 2,048
bytes.

| Probe | Flash (`.text` + `.rodata` + `.data`) | Static RAM (`.data` + `.bss`) |
| --- | ---: | ---: |
| Logger, feature off | 226,192 B | 168 B |
| Logger, ring, node and crash tail | 230,884 B (+4,692 B) | 2,248 B (+2,080 B) |

- RAM: the ring and 32 B of state. Each open of the node allocates 16 B. A call
  that the ring takes uses 192 B of stack for the line.
- Flash memory: about 4.7 KB. With the feature off, the image is the same as
  before the change.
- CPU time: a message that the ring and the console both take is formatted
  twice.
- Security and stability: only `root` and the `sudo` group read the node.
  An ASCII control character from a message, the escape character included,
  cannot reach a terminal through it. C1 control characters pass through.
- Maintainability: one ring serves every target.

## Alternatives that were rejected

- Binary records with a header, formatted on each read. A reader that takes a
  few bytes at a time needs the formatting state, which costs more code.
- A waker for a blocking follow. A writer can run in an interrupt handler, and
  one reader that polls does not need it.
- One lock for the writers and the panic handler. A panic during a write would
  deadlock.
- A level for each target or module. It needs a table in RAM.
