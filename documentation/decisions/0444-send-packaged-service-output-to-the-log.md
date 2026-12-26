# 0444. Send packaged service output to the log

- Status: Accepted
- Date: 2026-12-26
- Issue: [Core #1536](https://github.com/xila-project/core/issues/1536)
- Crates: `xila`, `xila-drivers-core`, `xila-device`, `xila-log`, `xila-services`
- Review trigger: A board needs all the messages of a service that writes more than one line each 10 seconds.

## Context

The supervisor of the packaged services (decision
[0381](0381-start-packaged-services-from-one-file-each.md)) gives the console to
each service. The login prompt is on the same console, so a message of a service
starts in the line of the prompt. The fault is only visual, so a correction must
cost little RAM.

Most boards with services also have the log ring and `/devices/log` (decision
[0380](0380-keep-recent-log-lines-in-a-text-ring.md)). Only `root` can open this
node for writing, and only the `sudo` group can also read it.

A record for each write is not sufficient. `eprintln!` of Rust makes one write
for each part of its text, and the services of Applications use it. The message
`sensor_node: broker 127.0.0.1: connected` would become several records.

## Decision

The feature `services_log` of `xila` adds a write side to `/devices/log` and lets
the supervisor use it. The feature enables both parts, and only if `services` is
also on. A board enables it with its log ring.

- The command `SET_SOURCE` changes one opening into a writer for one source. It
  needs an opening for writing, thus `root`. The mode of the node does not change.
- A writer refuses every command. A service that holds it cannot change its
  source, a level or the ring. A WebAssembly program can send commands to its
  standard streams, so this check is necessary.
- Each line becomes one record with the level information. A line that is longer
  than one line of the ring becomes two records, and the rest is lost. The ring
  gives the space (`ring::message_capacity`), so the two limits cannot differ. The
  first message of the services of Applications has 156 bytes and needs two.
- A write takes at most one line. If a line arrives in parts, the writer keeps them
  on the heap, at most two records and one byte. It frees them at the line feed or
  at the close.
- Control characters become spaces, and `?` replaces invalid UTF-8. The writer does
  this itself, because the console logger does not. No replacement is longer than
  the bytes that it replaces, so the text still fits in the record.
- An opening can write 8 lines at once, then one each 10 seconds. The next record
  gives the number of lines that were dropped.
- The writer keeps the end of the dropped text, at most one record. If no record
  comes after the dropped lines, the close writes their number and this text, also
  without the limit. The reason of a failure is often the last text.
- A duplicate, for example in a program that the service starts, begins with the
  rest of the burst of the original. After that, the two limits are independent.

The supervisor opens the log two times, for the output and for the error output, and
sets the source of each opening. The source is the user `service.<package>`. If this
name has more than 48 bytes, it is `service.<user identifier>`, because two packages
can have the same start. The name of the program is `wasm` for each WebAssembly
package.

If the device or its write side does not exist, the service gets the console as
before. After each other error, it gets the console too, and one warning gives the
reason.

## Impact on the design priorities

The state of a writer is 44 bytes on `thumbv7em-none-eabihf` (compiled alone with
Rust 1.100.0 on 2026-12-26). The other values of RAM are estimates from the code.

- RAM: about 200 bytes of heap for each running service: two writers, two copies of
  the source and the overhead of the allocator. For each stream, at most 300 bytes
  more while a line is not complete, and at most 150 bytes more while lines are
  dropped. Pipes that the supervisor reads need about 1.3 KiB for each service. No
  static RAM.
- Flash memory: 4,900 bytes. The linked image has 216,292 bytes with `services_log`,
  and 211,392 bytes with `services` and the log ring only (`mise run size:probe --
  --services`, `thumbv7em-none-eabihf`, 2026-12-26). Static RAM: the same in both
  images. Zero without `services_log` or without `services`.
- CPU time: no additional task and no wake-up.
- Security and stability: a normal user cannot write to the log. A service writes
  with its own name only.

## Effect of a service that writes all the time

A record of a 60-byte line with a source of 28 bytes takes about 120 bytes. A ring
of 2,048 bytes holds 17 of them, and a ring of 4,096 bytes holds 33. Without a
limit, a loop replaces the complete ring at once. With the limit, one stream that
writes 100 lines each second replaces a ring of 1,024 bytes in 10 seconds, of
2,048 bytes in 90 seconds and of 4,096 bytes in 250 seconds (simulation on a
computer with the code of the writer). Two streams need half of this time.
The limit delays the loss of the other records. It does not prevent it.

## Alternatives that were rejected

- Pipes that the supervisor reads. They need about 1.3 KiB of RAM for each
  service.
- One record for each write, without a buffer. It cuts the messages of Rust
  programs into parts.
- A mode of the node that permits a write by each user. A user could then fill the
  log.
- The level warning for the error output. Most messages there are not problems,
  and they would use the small budget that the ESP32 console has for errors.
- The console as before. It stays the best choice for a board without the ring.
- One opening and its duplicate in place of two openings. The shared position of the
  file needs as much memory as the second copy of the name. Two tasks on two
  executors that write at the same time can also get `WouldBlock`.

## Consequences

- A console logger that prints information records on the terminal of the login
  keeps the fault. The board must set the level of the console, as the ESP32
  boards do when a session starts.
- A person reads the messages of a service with the `log` command, as `root` or as
  a member of `sudo`.
- After a crash of the complete system, no close runs. The crash report then has
  neither an incomplete line nor the dropped text.
- A native service that writes in a loop without a wait does not give the
  processor back. The null device and memory files have the same property.
