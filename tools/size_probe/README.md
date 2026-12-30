# Core size probe

The standalone `no_std` probe links the default `xila` features, a second
build with RGB565 graphics and a third build with `multicast_dns` for
`thumbv7em-none-eabihf`. It matches the
Platforms `release-embedded` optimization settings, including the LVGL
optimization override. The linker keeps the probe entry point and the code
that it reaches. Runtime inputs keep the compiler from reducing the calls to
constant results.

The entry point starts a task, mounts LittleFS as the root file system,
authenticates a user, dispatches an executable and opens a TCP connection
through the network manager. The graphics build also initializes a display
and dispatches a graphics request. The probe supplies critical sections and
link-only clock and wake functions. The Core allocator takes its heap from
the caller. The probe reserves no fixed heap and requires no board drivers.

Run `mise run deps:npm` before the first build to install the font converter.
Then run `mise run size:probe` on x86-64 Linux with `curl`. The task verifies
the LLVM 22.1.8 Linux x86-64 download and uses its Clang and libclang. It selects
Python and the Rust compiler and its `llvm-size` tool from the pins in
`mise.toml`. It builds with the standalone Cargo lockfile and the English
locale. The job summary records both compiler versions.

Run `mise run size:probe -- --console-protocol` to compare the
`console_protocol` and `console_protocol_debugging` features with the default
build. The probe decodes runtime input and encodes the resulting messages.

Run `mise run size:probe -- --log-ring` to compare the default build with the
log ring buffer (2,048 bytes), `/devices/log` and the crash report tail.

Run `mise run size:probe -- --graphics-capture` to compare RGB565 graphics
with the capture path enabled and disabled. The probe reads every band of
an image from the graphics manager.

Run `mise run size:probe -- --keyboard` to compare the on-screen keyboard
with the same keyboard and the French and German glyph sets, the accent page,
the AZERTY layout and the QWERTZ layout.

Run `mise run size:probe -- --heap-statistics` to measure the optional
per-region heap query. The probe reads the heap through the global manager.

Run `mise run size:probe -- --services` to compare the `services` feature
with the default build. The probe spawns the services supervisor. The last two
rows compare the messages of the services on the console and in the log.

Run `mise run size:probe -- --tcp-client-device` to compare the
`tcp_client_device` feature with the default build. The probe mounts the
device.

Run `mise run size:probe -- --mqtt` to compare the default build with the
`mqtt` feature and with the `mqtt_last_will` feature. The probe mounts the
device.

Run `mise run size:probe -- --multicast-dns-services` to measure one announced service.

Run `mise run size:probe -- --code-store` to measure the immutable image store.
The probe reserves, writes, verifies, activates, leases and retires an image.
The caller supplies the backend and the store uses the stack.

Run `mise run size:probe -- --native-stored-image` to compare the launch of a
native program from the code store with the store and the RAM loader, alone and
together. The last row adds installation from a zero-based ELF file in 256-byte
chunks. It excludes package policy and the claim file. The rows
`native_executables` and `native_stored_executables` start an installed program
through `execute`: the first one copies it to RAM, the second one runs it from
the code store.

Run `mise run size:probe -- --http-server` to measure the `xila_http`
`server` feature. The probe parses a request with 16 header slots and
writes a response with one extra field. It does not decode a body.

Run `mise run size:probe -- --volume-statistics` to compare the
`volume_statistics` feature with the default build. The probe reads the size
and the free space of the root volume.

These comparisons do not update the baseline or use its growth limits.

The report counts `.text + .rodata + .data` as flash and `.data + .bss` as
static RAM. These totals exclude other allocated sections such as
`.ARM.exidx`, `.init_array` and `.got`, as well as linker padding.
Each feature set can grow by up to 1,024 bytes of flash and must stay within
1,024 bytes below the flash baseline. Static RAM must match the checked-in
baseline with no growth and no decrease, because a baseline that is too large
hides later growth. In the merge queue and on `main`, only growth fails: the queue adds the
decreases of several pull requests, and none of them can record the sum. The
next pull request then records the new sizes.

The committed `tools/size_probe/baseline.json` records the sizes that the
Bare metal job measures on the GitHub hosted runner. The job summary prints
the exact JSON to copy into the file. Keep `mise run size:update-baseline`
for local use. For an intentional change, take the new baseline from the CI
job summary, commit `tools/size_probe/baseline.json`, and add a line
`Size baseline update: <reason>` to the pull request body. Write the actual
reason after the marker. CI requires this line when the baseline differs
from the pull request base. An edit of the description does not start CI
again. The size probe reads the present description, so add the line and then
run the failed Bare metal job again. A reviewer must also read the diff of
`.github/workflows/ci.yml` and `tools/size_probe/measure.py` in any pull
request that changes `baseline.json`, because a pull request can edit the
guard itself.

Static RAM (`.data` + `.bss`) is exact across build environments. `.text`
can differ by a few hundred bytes between machines even with the pinned
compiler. Measured on 2026-12-02 on three environments (the author machine,
a GitHub hosted runner and another local machine), the default `.text`
ranged from 182,284 to 182,492 bytes and the graphics `.text` from 674,972
to 675,396 bytes, while `.rodata`, `.data` and `.bss` stayed identical. This
variance is why flash has a 1,024-byte tolerance. The cause is not
identified yet; see
[Core #1065](https://github.com/xila-project/core/issues/1065).

The probe installs a console logger in each build, as a firmware does. Without
a logger, the linker removes each log call and its message. The sizes thus
include the log calls and messages that the probe reaches. They do not include
the console driver of a board.

The binary is for link measurements only. The report excludes heap use at
run time, stack depth, board drivers and board linker layouts. Use the
Platforms board reports to track firmware images. See
[Platforms #321](https://github.com/xila-project/platforms/issues/321).

The `terminal_interrupt` feature exercises foreground selection, delivery
and consumption. Compare it with the default build on the same target.
