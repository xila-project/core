# Core size probe

The standalone `no_std` probe links the default `xila` features and a second
build with RGB565 graphics for `thumbv7em-none-eabihf`. It matches the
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

Install Clang 22 and its libclang library. Run `mise run deps:npm` before the
first build to install the font converter. Then run `mise run size:probe`.
The task selects the pinned Rust compiler and its `llvm-size` tool. It builds
with the standalone Cargo lockfile and the English locale.

The report counts `.text + .rodata + .data` as flash and `.data + .bss` as
static RAM. Each feature set can grow by up to 1,024 bytes of flash and zero
bytes of static RAM against the checked-in baseline. For an intentional
change, run `mise run size:update-baseline` and commit the new
`baseline.json`. Explain the reason for the baseline change in the pull
request body.

The binary is for link measurements only. The report excludes heap use at
run time, stack depth, board drivers and board linker layouts. Use the
Platforms board reports to track firmware images. See
[Platforms #321](https://github.com/xila-project/platforms/issues/321).
