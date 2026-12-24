# 0381. Start packaged services from one file each

- Date: 2026-12-18
- Status: Accepted. [0406](0406-restart-an-always-service-without-a-limit.md)
  replaces the restart limit of the `always` policy.
- Issue: [Core #1286](https://github.com/xila-project/core/issues/1286)
- Related: [0224. Deny network access unless a launch grants it](0224-deny-network-access-unless-a-launch-grants-it.md)

## Context

Each board starts the shell and nothing else. A user who installs a headless
package, for example a sensor that publishes over MQTT, must log in and start
it by hand after every reset. If the program stops, nothing starts it again.
Core reserves `/system/services` and creates it at boot, but no code reads it.

Core keeps its other settings in small JSON files that root writes, such as
`/configuration/system/time_zone.json`, and decodes them with `miniserde`.

## Decision

Put one JSON file for each service in `/system/services/<name>.json`. It names
the program (`executable`), and optionally its `arguments`, its `restart`
policy (`never`, `on_failure` by default, `always`) and its `network` rights
(decision 0224). The README of `xila-services` gives the format. Unknown keys
are ignored. A file must be a regular file of at most 512 bytes, written by
root only, as for the other configuration files.

Add the subsystem crate `xila-services`, behind the `services` feature of the
`xila` facade, off by default. One supervisor task reads the directory one
time at start-up and starts each service through `executable::execute_with`.
It sleeps until a service ends, a back-off ends or its task gets a signal:
`JoinHandle::poll_join` registers the waker of the supervisor with each
running service, and `Manager::send_signal` wakes the task. It restarts a
service that ended when its policy asks for it, after a back-off of 1, 2, 4, 8
and 16 seconds. After 5 consecutive restarts the service stays stopped until
the next boot. A run of 60 seconds or more sets the count back to zero. A
program that fails to start counts as a failure. The supervisor returns, and
frees its memory, when no service can start again.

A service runs with the identity of the supervisor, which is root on the
current boards. The supervisor therefore starts a program only when root alone
can have written the program and every directory of its path, and when no
component of the path is a symbolic link. `execute_with` resolves the path
again after this check; with these conditions no other user can replace the
program in between. The service files and the configuration files use the
same check, `file_system::Statistics::is_written_by_root_only`.

The services are ordinary descendants of the board task that starts the
supervisor, not members of the `services` list of `lifecycle::Supervisor`. The
shutdown pipeline commits storage while that list runs, and a packaged program
can write files. After a lifecycle request or a termination signal, the
supervisor starts nothing and waits for the running services to end.

## Impact on the design priorities

- RAM (`-Zprint-type-sizes`, `thumbv7em-none-eabihf`, 2026-12-19): the task
  future is 224 bytes while any service runs or waits. The launch future
  (1,368 bytes) and the read future (408 bytes) are boxed and live only while
  a service starts or the files are read. Each service adds an entry of at
  most 44 bytes (checked at compile time) plus its path and arguments. Static
  RAM does not change.
- Flash memory (size probe with `xila/services`, 2026-12-19): 11,612
  bytes more (`.text` +11,136, `.rodata` +476). The crate is about 7,540
  bytes. The rest is file system, `miniserde` and launch code that boards
  already link, so this is an upper bound. Zero with the feature off.
- Processor time: no periodic wake-up.
- Security and stability: files and programs written by root only, no network
  unless granted, bounded restarts.

## Alternatives that were rejected

- One list in `/configuration/system/startup.json`. A package cannot add or
  remove its entry without a read, change and write of a shared file.
- One task for each service. Each task holds the large launch future of
  `executable::execute_with`. One supervisor holds one launch future at a time.
- A check each second. It wakes a battery-powered board for as long as a
  service runs, and it delays the shutdown by up to one second.
- Keeping the launch future in the task future. The task future would stay at
  about 1.5 KB while any service runs.
- Accepting a program after a check of the program file only. A user who can
  write one of its directories could replace it before `execute_with` opens it,
  and the program would run as root.

## Consequences

The board starts the supervisor after it took the list of its runtime tasks for
`lifecycle::Supervisor`, and mounts the three standard stream devices. A
service that crashes the firmware is a crash loop of the board: the board calls
the boot guard's `mark_stable` only after the services ran for some time, or
skips `services::start` after consecutive crashes. Left for later: a service
identity other than root (#1304), start at login, order between services, a
shell command, and service files in packages.
