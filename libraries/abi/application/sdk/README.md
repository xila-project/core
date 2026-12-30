# Xila native SDK

Compile C against picolibc and a POSIX layer, or Rust against the raw
`xila-sys` bindings. Link a static PIE and run it on Xila without rebuilding
the firmware.

No Xila release contains the SDK archives yet. Until then, use an application template,
which builds the SDK from Core
([C](https://github.com/xila-project/native_c_application_template),
[Rust](https://github.com/xila-project/native_rust_application_template)), or see
[Building the SDK](#building-the-sdk).

To get the SDK for a Xila release that contains it:

1. Open the `vX.Y.Z` release that matches your Xila installation on the
   [Platforms releases page](https://github.com/xila-project/platforms/releases).
2. Download `SHA256SUMS` and `xila-sdk-<xila_version>-<target>.tar.zst` for
   your target. `<xila_version>` is the major and minor version of the release.
   For example, Xila `v0.1.0` uses `xila-sdk-0.1-thumbv7em-none-eabihf.tar.zst`
   for Cortex-M4F. The archive name does not show the patch version. Record
   the release tag next to the archive, so that you can tell which patch
   release it came from.
3. From the download directory, run
   `LC_ALL=C sha256sum --check --ignore-missing SHA256SUMS` (GNU coreutils).
   Make sure that the output has an `OK` line for your archive:
   `--ignore-missing` skips an absent file, and the command succeeds when one
   other listed file matches. The check finds a damaged
   download. It does not prove who made the release, because `SHA256SUMS`
   comes from the same release as the archive.
4. Extract the archive. Each archive includes `COPYING.picolibc` and
   `LICENSE-xila.md`.

Core CI also uploads each build as a workflow artifact named
`xila-sdk-<target>`. Workflow artifacts need a GitHub sign-in and expire after
the repository's retention period (90 days by default), so use the release
assets for application builds.

| Target | Class | Float ABI | Compiler runtime |
|---|---|---|---|
| `x86_64-unknown-linux-gnu` | the host Platforms runs on Linux, x86-64 | none | none needed |
| `aarch64-unknown-linux-gnu` | the host Platforms runs on Linux, AArch64 | none | none needed |
| `thumbv7em-none-eabihf` | Cortex-M4F | hard | Arm GNU toolchain's `libgcc.a` |
| `riscv32imac-unknown-none-elf` | ESP32-C6 class RV32IMAC | soft (`ilp32`) | bare-metal RISC-V GCC's `libgcc.a` |
| `riscv32imafc-unknown-none-elf` | ESP32-P4 class RV32IMAFC | single (`ilp32f`) | bare-metal RISC-V GCC's `libgcc.a` |
| `xtensa-esp32s3-elf` | ESP32-S3 | toolchain default | Espressif `xtensa-esp32s3-elf-gcc`'s `libgcc.a` |

The released RISC-V archives use the bare-metal RISC-V GCC runtime. A local
build uses Espressif `riscv32-esp-elf-gcc`'s `libgcc.a` only when the
bare-metal RISC-V GCC is not installed. Before building picolibc, the SDK
builder links `__clzsi2` from the selected runtime as a static PIE. If that
fails, install `gcc-riscv64-unknown-elf` with the target multilib. Espressif
GCC 16.1.0 uses absolute references to `__clz_tab` in this helper
([Core #918](https://github.com/xila-project/core/issues/918)).
If neither compiler is installed, the builder packages the SDK without this
check. Supply the runtime when you link the application.

The RISC-V images do no gp relaxation: the link defines no `__global_pointer$`
(and never passes `--relax-gp`), and `check_elf.py` rejects an image that defines
it, because the image's gp is not the firmware's. Call relaxation (pc-relative
`jal`) stays on: it is valid in a position-independent executable. They cannot
run on the Linux host loader, so CI validates them structurally with
`check_elf.py`, like Cortex-M.

A RISC-V image must keep its `.riscv.attributes` section. The loader reads
`Tag_RISCV_arch` and rejects an image without it or with an extension that the firmware
lacks. `build.py verify` applies the same check to each example image. The extensions of
each target are in `libraries/native_loader/riscv_targets.txt` and `riscv_extensions.txt`.

The ESP32-S3 SDK selects the ESP32-S3 compiler and runtime libraries. It
sets the windowed call ABI and PC-relative literal mode from
`libraries/native_loader/xtensa_targets.txt`. The linker treats ABI warnings
as errors. Keep `.xtensa.info` in the linked image. The loader and
`build.py verify` both require it. The note gives the call ABI and literal
mode. Build any external object, archive or assembly source for the ESP32-S3,
because the note gives no CPU model or optional instruction requirements.
The Xtensa Rust compiler omits this note, so the loader rejects Rust guest
images. The `xila-sys/link` feature has no Xtensa target configuration.

The SDK libraries for the ESP32-S3 do not use `S32C1I`, the atomic instruction
of this chip, because PSRAM does not support it and the native heap can place a
`FILE` in PSRAM. Picolibc is built with `atomic-ungetc=false`. The stream lock
protects the `ungetc` buffer. A program that calls `getc_unlocked`,
`getwc_unlocked`, `ungetc_unlocked` or `ungetwc_unlocked` must hold that lock
(`flockfile`) when it shares the stream between threads. `build.py build` fails
if an SDK library contains the instruction.

The same limit applies to your program. The CMake toolchain file compiles C
with `-mdisable-hardware-atomics`. An atomic read-modify-write operation
(`stdatomic.h`, `__atomic_*` or `__sync_*`) is then a call to a function that
the SDK does not have. An atomic load or store of a type that is not 1, 2 or 4
bytes is also such a call. The link of a loaded program and `link-archive` fail
with an explanation. Both also fail if the program never calls the function
that contains the operation. Use a `pthread` mutex.

The toolchain file sets the option for C only, and `-DCMAKE_C_FLAGS` replaces
it. Add the option yourself to each other compilation. `link-archive` rejects
an input that contains `S32C1I`. The link of a loaded program does not find the
instruction in an object or a prebuilt library that was compiled without the
option, for example the `libstdc++.a` of the toolchain. An update in PSRAM can
then be lost without an error
([core#1382](https://github.com/xila-project/core/issues/1382)).

## Layout

```text
xila-sdk-0.1-<target>/
  sdk.json                  target, Xila version (`abi`), picolibc pin and options, compiler
  COPYING.picolibc          picolibc's licence (BSD); LICENSE-xila.md is Core's (Apache-2.0)
  include/                  picolibc headers, xila/application.h, xila/stubs.h,
                            xila/graphics.h, xila/stack.h, xila/posix.h,
                            sys/random.h, sys/socket.h,
                            netinet/in.h, netinet/tcp.h, arpa/inet.h, netdb.h,
                            pthread.h, semaphore.h
    posix/stdlib.h          wrapper for the SDK's getenv declaration
  lib/
    crt0.o                  _xila_start: checks the startup and calls xila_main
    crt0_linked.o           xila_linked_start, for a program linked into the firmware
                            (link-archive): also checks the minor version, no ABI
                            note, no _xila_start
    atomics.o               ESP32-S3 only: makes the linker explain a reference to an
                            atomic function
    libxila.a               indirect-call stubs for every XilaSystemTable slot, and the graphics
                            functions of xila/graphics.h
    libxila_posix.a         the POSIX layer; also defines xila_main, which calls main
    libc.a, libm.a          picolibc (libm.a is empty: the math library is inside libc.a)
    xila-static-pie.ld      the loader's linker script
    stored.ld               immutable programs for the code store, except on Xtensa
  rust/xila-sys/             standalone Rust crate
    Cargo.toml, Cargo.lock
    src/                    raw bindings, optional entry runtime and graphics module
    build.rs                supplies the guest linker arguments with the link feature
    xila-static-pie.ld      copy of the loader's linker script used by build.rs
  bin/                      shared_library.py and check_elf.py, except on Xtensa
  cmake/xila-toolchain.cmake
  share/xila/example/hello  the example below
  share/xila/example/hexdump  the hexdump utility (hex + ASCII dump and its -r reverse)
  share/xila/example/window  a window in C, C++ and Zig
```

## Building an immutable library

The SDK includes an experimental linker for immutable libraries
on all targets except Xtensa. It requires Python 3.12 or later and
`ld.lld`. Compile position-independent objects. Export functions with the
C calling convention. Pass writable state as an argument. The library must
have no writable static data, lifecycle arrays or thread-local data.
Only imported function calls through procedure linkage table slots are supported.
Keep the application startup objects and the C runtime in the application.

Run these commands from the extracted x86-64 SDK directory. The two
examples export the same function from C and from Rust.

```sh
clang --target=x86_64-unknown-none-elf -fPIC -Os -nostdinc -isystem include \
  -isystem "$(clang -print-resource-dir)/include" \
  -c share/xila/example/library/version.c -o version.o
python3 bin/shared_library.py --export library_version --output libversion.so.1 version.o
cargo build --offline --locked --manifest-path rust/xila-sys/Cargo.toml --target-dir build
rustc --edition=2024 --crate-type=lib --emit=obj -C panic=abort -C relocation-model=pic \
  -C opt-level=z --extern xila_sys=build/debug/libxila_sys.rlib \
  share/xila/example/library/version.rs -o version-rust.o
python3 bin/shared_library.py --export library_version --output librustversion.so.1 version-rust.o
```

Repeat `--export` for each public function. Use a library name of the form
`libname.so.1`. The version is 1. The linker produces two files. Link a
consumer against `libname.so.1.link`, which retains ELF symbol names.
Keep `libname.so.1` for loading. It has a compact export table and a zero
entry point. The static executable loader rejects both library files.
On Cortex-M the `.link` file has no function types, because LLD emits a
faulty tail call to a typed import. Do not link against another copy.
Pass the absolute path of the `.link` file to `target_link_libraries` in
a CMake application. For a library that calls another library, add the
provider's `.link` file after the object files on the linker command line.
Keep the ELF section headers. The loader binds all calls before execution.
The static image checker rejects these dynamic dependencies.

### Open a library at run time

Enable `dynamic_loading` in the firmware and attach a library store to
the native format. Include `<dlfcn.h>` in the application. The archive
includes these functions as a separate object. Only applications that
reference them pull it into the link.

Use `dlopen("libversion.so.1", RTLD_NOW | RTLD_LOCAL)` to load a library
and bind its dependencies. Paths, lazy binding and global lookup are
unsupported. Use `dlsym(handle, "library_version")` to find a function
in that library. Keep the handle open while any thread uses the pointer.
Each successful open needs one `dlclose`. A process exit releases all
remaining handles. A failed operation sets an error for the calling
thread. Read and clear it with `dlerror()`. Error reporting needs one
available thread key per process.

A Rust program has no `dlopen`. It calls the functions of `XilaStartup.loading`, which
return a status in place of the text of `dlerror()`.

See `share/xila/example/library/loading.c`. Install `libversion.so.1`
in the configured directory before you run the example.

## Building an application

Needs `clang`, `lld` and CMake 3.20 or newer (the shipped examples set
`cmake_minimum_required(VERSION 3.20)`). On Cortex-M and RISC-V the 64-bit and soft-float
helpers come from a compiler runtime: install the Arm GNU toolchain
(`gcc-arm-none-eabi`) or the bare-metal RISC-V GCC (`gcc-riscv64-unknown-elf`,
which provides the `rv32imac`/`ilp32` `libgcc.a`; it does not need newlib), or pass
`-DXILA_BUILTINS_LIBRARY=<libgcc.a>`.

```sh
tar --zstd -xf xila-sdk-0.1-thumbv7em-none-eabihf.tar.zst
cmake -S share/xila/example/hello -B build \
  -DCMAKE_TOOLCHAIN_FILE=$PWD/xila-sdk-0.1-thumbv7em-none-eabihf/cmake/xila-toolchain.cmake \
  -DCMAKE_BUILD_TYPE=MinSizeRel
cmake --build build        # build/hello.elf
```

Your own project is an ordinary `CMakeLists.txt` with `add_executable`. The
toolchain file compiles with `-D_GNU_SOURCE -fPIE -ffunction-sections`, links with
`ld.lld` directly (`-pie --no-dynamic-linker -Bsymbolic`, the SDK linker script, crt0,
then `libxila_posix`, `libxila`, `libc` and the compiler runtime as one group) and
names executables `*.elf`. `CMAKE_EXE_LINKER_FLAGS` takes `ld.lld` flags, without
`-Wl,`. The loader runs constructors and destructors from the lifecycle arrays
([loader README](../../../native_loader/README.md#constructors-and-destructors)). It
rejects an image with `DT_INIT`, `DT_FINI` or `PT_TLS`, so `__thread` variables are not
supported. `link-archive` rejects constructors. For `dlopen`, see
[Open a library at run time](#open-a-library-at-run-time).

For custom C builds, put `<sdk>/include/posix` before `<sdk>/include` on the
system include path. The SDK's `<stdlib.h>` wrapper includes picolibc's header
and binds `getenv` to a symbol the compiler treats as an ordinary function.

The firmware must include Core's `NativeFormat`. Two features select the files that it
starts:

- `native-executables` starts a native program only from an installed package. Build,
  sign and install the package with the commands of the application template.
- `native-dev` also starts each ELF file that the user can execute. Use it only for
  development: copy `hello.elf` to the file system and execute it.

On a Linux computer, the native example of Platforms runs the x86-64 or AArch64 image
([instructions](https://github.com/xila-project/platforms/blob/main/examples/native/README.md#native-programs-of-packages)).
`main(int argc, char **argv)` receives the arguments. For a native executable, `argv[0]` is its launch name
(the executable's basename when launched through `executable::execute`). A linked
entry with no process capability gets an empty `argv[0]`.
Returning from `main` uses `exit` and performs the cleanup described below.
Both `exit` and `_exit` close the descriptors the program left open. `_exit`
discards buffered output and skips exit handlers.

### The example

`share/xila/example/hello/hello.c` exercises `printf`/`snprintf`, `malloc`, files
(`open`, `read`, `write`, `lseek`, `pread`, `fstat`, `rename`, `unlink`), directories
(`mkdir`, `chdir`, `getcwd`, `opendir`, `readdir`), `fopen`/`fgets`/`fprintf`,
clocks, `nanosleep`, `getentropy` and `getenv`. It writes its files in the home
directory of the user, which must exist. Core's test builds it with this
toolchain file and runs it through the VFS, the executable dispatch table, the
native loader and the ABI table (`libraries/executable/tests/sdk.rs`).

`share/xila/example/hexdump/hexdump.c` is a small POSIX C11 utility:
`hexdump [-n length] [-s skip] [-c columns] [-r] [-h] [file ...]` prints the
canonical hex + ASCII dump of each file (or of stdin) and `-r` reverses it back
to raw bytes. It uses only `getopt`, stdio, `strerror(errno)` and the heap, keeps
no mutable statics of its own and fits a few hundred bytes of stack, so it also
shows the footprint a real application has on a microcontroller. `sdk:verify`
builds its `hexdump.elf` and its `link-archive` archive (`libhexdump.a`, entry
`xila_linked_hexdump`) for every target and reports both sizes, and Core's test
runs the same suite against the loaded ELF and the linked archive
(`libraries/executable/tests/sdk.rs`, `test:native-loader`).

### Declare the stack size

A program can declare the usable bytes of the stack of its main thread. Write the
declaration one time, outside a function. In C:

```c
#include <xila/stack.h>

XILA_STACK_SIZE(6144);
```

In Rust, use `xila_sys::stack_size!(6144);`. Both refuse zero when they compile.

| Declaration | Stack of the program |
|---|---|
| None | The default of the board. The SDK declares no size |
| 1 to 2047 bytes | 2048 bytes |
| Up to the maximum of the board | The declared size, rounded up to 16 bytes |
| Above the maximum of the board | None. The launch fails with `StackTooLarge`, which gives both values |

Do not use the linker option `-z stack-size`. The linkers ignore it with the linker
scripts of the SDK.

The declaration is for a program that the loader starts. For a program that is linked
into the firmware, set `stack_size` in `linked_executable!`. `link-archive` refuses an
object with the declaration.

To measure the need of a program:

1. Build a firmware for your target with the feature `xila/linked-stack-high-water-mark`
   and with debug logs.
2. Declare the maximum of the board. If this is not sufficient, build the test firmware
   with a larger `with_maximum_stack_size`. Then run each function of the program: errors,
   long paths and the largest input.
3. Read the line `Linked program stack high-water mark: <used> / <size> bytes` in the log.
   It appears when the program returns or exits, also for a program that is not linked
   into the firmware. A cancelled program writes no line. The host fills the stack with a pattern before the start and looks for the
   lowest changed byte.
4. Add a margin for the interrupts of the board and for the paths that you did not run.
   An interrupt uses the stack of the program that it stops.

The result is valid for one processor architecture, one compiler and one optimization
level. A Linux computer needs much more stack than a board. See
[decision 0454](../../../../documentation/decisions/0454-let-a-native-program-declare-its-stack-size.md).

## Link a program for installation in the code store

For Arm or RISC-V, build a position-independent object without writable static
storage. Set `SDK` to the SDK directory and `RUNTIME` to the compiler runtime
archive for the same target. Use the zero bases for a movable program.
The firmware supplies the startup accessor when it installs the signed file.

```sh
ld.lld -pie --no-dynamic-linker -Bsymbolic --apply-dynamic-relocs \
  -z max-page-size=16 --gc-sections --build-id=none \
  --defsym=EXECUTION_BASE=0 --defsym=DATA_BASE=0 --defsym=XILA_CURRENT_STARTUP=0 \
  -T "$SDK/lib/stored.ld" "$SDK/lib/crt0.o" hello.o -L"$SDK/lib" \
  --start-group -lxila_posix -lxila -lc "$RUNTIME" --end-group -o hello.elf &&
llvm-objcopy --strip-all --set-section-flags .got=alloc,readonly,contents \
  --set-section-flags .dynamic=alloc,readonly,contents \
  --set-section-flags .data.rel.ro=alloc,readonly,contents hello.elf
```

LLD marks these sections writable. Clear this flag only on linker metadata
and relocated constants. Keep the section headers, relocation table and target
attributes. Use `--strip-all`. The installer rejects `--strip-sections` output.
Sign the resulting ELF file. Use it with the `install_stored_image` feature.
The table must fit in the first 4096 bytes with the headers, notes and dynamic
section. The linker checks this limit. Allow about 460 pointers on Arm or
300 on RISC-V. Each relocated pointer in a string or function table uses
one entry. The installer accepts one table in increasing target order.

## Link an SDK example

Use `link-example` to create a linked archive for `hello` or `hexdump` from a
built SDK. Use the same target as the SDK. The entry symbol is
`xila_linked_<name>`.

```sh
python3 tools/sdk/build.py link-example --target thumbv7em-none-eabihf \
  --sdk <sdk> --output libhexdump.a hexdump
```

## Linked C programs: `link-archive`

A C program can also be linked into the firmware itself, instead of being loaded as an
image. The SDK's `link-archive` command turns one such program into a static archive
whose only global defined symbol is its entry:

```sh
# Compile the program with -fPIE, like every SDK object (crt0_linked.o included), and
# the SDK's headers: position-independent code links into both the firmware's image and
# PIE host binaries (Linux tests, Rust test binaries), which non-PIC code cannot.
clang --target=x86_64-unknown-none-elf -c app.c -o app.o \
  -std=gnu11 -Os -fPIE -ffunction-sections -fdata-sections -fno-stack-protector \
  -fno-unwind-tables -fno-asynchronous-unwind-tables -D_GNU_SOURCE -nostdinc \
  -isystem <sdk>/include/posix -isystem <sdk>/include -isystem <clang resource dir>/include
# Localize it: one archive, one global symbol.
python tools/sdk/build.py link-archive \
  --sdk <sdk> --entry my_app --output libmy_app.a app.o
```

`link-archive` runs `ld.lld -r` over `<sdk>/lib/crt0_linked.o`, your objects or archives
and `--start-group <sdk>/lib/libxila_posix.a <sdk>/lib/libxila.a <sdk>/lib/libc.a
[compiler runtime] --end-group` (the compiler runtime, Arm's or RISC-V's `libgcc.a`,
joins the group when the SDK's target has one and its cross compiler is installed;
`--builtins <archive>` adds one explicitly), producing one relocatable object with
`xila_linked_start` and your `main` pulled in. It then inspects the undefined symbols
(`llvm-nm --undefined-only`): every weak undefined one is resolved to the absolute 0, so it
reads as null in the firmware instead of binding to a host symbol (glibc's `stderr` in a
Linux PIE test binary, for example), and any strong undefined symbol is an error unless
the firmware provides it (`__xila_current_startup`, or `--allow-undefined <symbol>`).
It then renames `xila_linked_start` to `--entry` and localizes every other symbol
(`llvm-objcopy --redefine-sym`, then `--keep-global-symbol=<entry>`), and packs the
result with `llvm-ar rcs`. `--entry` must be a C identifier
(`^[A-Za-z_][A-Za-z0-9_]*$`). On a RISC-V target, `link-archive` first reads the
architecture attribute of each input and rejects an input that has none, has another
base, or needs an extension that the firmware target lacks (for example `f` on
`riscv32imac-unknown-none-elf`). On Xtensa, it requires a compatible
`.xtensa.info` note in each input object and archive member.

Every libc, POSIX, crt0 and application global or static of the program becomes local,
so `main`, `malloc`, `printf`, `exit`, `environ` and `getopt`
never collide with the host firmware's symbols, with bare-metal `compiler_builtins`,
or with another linked program's. Two archives built this way link into one firmware
without a single colliding symbol, and `nm <lib.a>` shows the entry as the only global
`T` symbol and no undefined one except the allowed ones.

`crt0_linked.o` is `crt0.c` compiled with `-DXILA_SDK_LINKED` and the same `-fPIE` as every
other SDK object: it emits no `.note.xila.abi` and no `_xila_start`, and defines
`int32_t xila_linked_start(const XilaStartup *startup)` with the same check of the
startup size, the system table and the major version as `_xila_start`. It also checks the
minor version, because no loader does it for a linked program: before 1.0, the SDK and the
firmware must have the same minor version. It checks that
`__xila_current_startup()` returns the supplied startup block before it calls
`xila_main`. Linked stubs return `XILA_STATUS_UNAVAILABLE` outside a process.

### Relaunching a linked program

The POSIX layer allocates a fresh record on the process heap before `main`.
It holds the descriptor table pointer, standard streams, file list, libc lock,
environment cache and exit state. Each linked standard stream adds one file
object and its buffer. The host releases this memory even after cancellation.
Optional modules reset their own globals at launch. These include the
environment table, exit handlers, child list and thread keys.

The option parser shares one cursor across the threads of a process.
Each process that links `getopt`, `getopt_long`, `getopt_long_only` or their public
variables gets its own record in the process heap. The record takes 28 bytes on
32-bit targets before alignment. The SDK headers expose `optarg`, `optind`,
`opterr` and `optopt` as lvalue macros. Before the first call `optarg` is null,
`optind` is 1, `opterr` is 1 and `optopt` is `'?'`. Set `optind` to zero to restart
a parse at any point.

The macros have three limits:

- Include `<getopt.h>` or `<unistd.h>`. A program can then also declare
  `extern int optind;` itself. Without these headers, that declaration does not link.
- A structure member, a parameter or a local variable cannot have one of these four
  names. Remove the macro with `#undef` after the headers if a program needs the name.
- Compile old objects again: the four symbols do not exist in the library.

A shared library must not link the parser. The main program allocates the record, and
the build of the library does not detect the error.

Known picolibc limits: file-static heap state inside picolibc's `hcreate`/`hsearch` hash
table and `getpwent`/`getgrent` stream iterators is not exposed for reset, so avoid those
functions in relaunched linked programs.

Application-owned C `static` variables are different: they live in the program's own
`.data`/`.bss`, which persists across launches of the same program. Initialize them at the
top of `main` (or use the `exclusive` form and accept one instance at a time) if a relaunch
must not see the previous run's values.

Link the archive into the firmware and run it with `xila-executable`'s linked-program
support, in the `exclusive` form, because two concurrent launches of the *same* program
share that program's `.data`/`.bss`:

```rust
executable::linked_executable!(unsafe pub MyApp => my_app, exclusive, stack_size = 64 * 1024);
```

`mount_executables!` mounts the declared type like any other executable. A second
concurrent launch of an exclusive program fails immediately with `BUSY_FAILURE` (16,
`EBUSY`) without touching the entry or its globals; the slot is released when the
program returns or exits, and also when its run is cancelled while suspended.
`executable::run_linked_exclusive` and `executable::ExclusiveSlot` are the underlying
API. Use the plain (non-exclusive) form only for programs whose globals are safe to
share between concurrent instances, such as a Rust program that keeps its state in the
host's per-process startup block. Two *different* localized programs can run
concurrently in the plain form: their localized globals are private to each.

## Rust

Add `xila-sys` to your application's `Cargo.toml` and replace `<core-commit>`
with the full commit SHA for the Core revision you build against.

```toml
[dependencies]
xila-sys = { git = "https://github.com/xila-project/core.git", rev = "<core-commit>", features = ["link"] }

[profile.dev]
panic = "abort"

[profile.release]
panic = "abort"
```

You can also use a path dependency on `rust/xila-sys` from the SDK archive.
The raw bindings and runtime API can be checked with Rust 1.100. The crate
has no dependencies and exposes the same startup record,
opaque capabilities, ABI constants and table as the C header. Calls through the
table are unsafe. Follow the ABI's buffer, lifetime and ownership rules,
especially for the borrowed startup streams. `Status` preserves every 32-bit
value, including status codes introduced by later hosts. Use `Mutex::ZERO` and
`Condition::ZERO` for initial synchronization storage.

The `link` feature enables `runtime`, which provides `xila_sys::entry!(main)`.
The entry macro emits `_xila_start` and the ELF ABI note, checks both sizes and that the
table's Xila version is compatible with the one the crate was generated for, then calls your `unsafe fn main(*const xila_sys::XilaStartup) -> i32`.
The result is the process exit status. During entry, `xila_sys::runtime::system_table()`
returns `Some(&XilaSystemTable)`, and it returns `None` outside entry. Define a
`#[panic_handler]` and call `xila_sys::runtime::panic_abort()` to report
`panicked` on standard error and exit with status 134. If you use
`alloc`, you can install `xila_sys::runtime::ProcessAllocator` as your
`#[global_allocator]`. The host reclaims the guest heap on exit.

Save this as `.cargo/config.toml` in the application:

```toml
[unstable]
build-std = ["core", "alloc", "compiler_builtins"]
build-std-features = ["compiler-builtins-mem"]

[build]
rustflags = ["-C", "relocation-model=pic", "-C", "linker=rust-lld"]
```

Use the `nightly_version` pinned in Core's [`mise.toml`](../../../../mise.toml)
and install its `rust-src` component. Build a `#![no_std]`, `#![no_main]`
binary with an explicit target so the PIC flags also apply to the rebuilt
sysroot while build scripts still use the host configuration.

```sh
XILA_NIGHTLY='<nightly_version from the pinned Core revision>'
rustup toolchain install "$XILA_NIGHTLY" --profile minimal --component rust-src
cargo +"$XILA_NIGHTLY" build --release --target thumbv7em-none-eabihf
```

The supported targets are `x86_64-unknown-linux-gnu`, `thumbv7em-none-eabihf`
and `riscv32imac-unknown-none-elf`. Cargo's nightly `build-std` is needed
because the prebuilt bare-metal `core` is not position-independent.
You can omit `alloc` if your application never uses it. A future dedicated
Xila target with `std` would start as tier 3 and would still need a source
build of its sysroot.

On the guest nightly, `link` supplies the linker script and all Xila
link arguments, including the target's data alignment. It uses rustc's
nightly support for forwarding link arguments from a library to its
consumer. Direct GNU-style linking uses the `rust-lld` bundled with Rustup,
so the application needs no system LLVM install, custom linker script,
C startup object, or libc.

Enable only `runtime` when building host tests or doctests that use the runtime
API. Cargo unifies dependency features within a build, so keep host tests and
guest builds that enable `link` in separate Cargo invocations. To keep host tests
off `link`, put the host-tested code in a library that depends on `runtime` only,
or enable `xila-sys/link` through a feature of the application. A bare-metal build
with `runtime` but not `link` does not link (`cannot find entry symbol _start`), so
`xila-sys` warns that it needs `link`.

From a Core checkout on Linux x86-64 with Rustup and `llvm-size`:

```sh
mise run sdk:rust-example
```

This builds `sdk/rust/hello` for Linux x86-64, Cortex-M4F and RV32IMAC, checks
all three ELFs with `tools/sdk/check_elf.py`, and runs the Linux image through
`executable::execute`. The program reads the monotonic clock, exercises the
process heap by growing a `Vec` and resizing a 64-byte-aligned block, writes to
its borrowed stdout and returns status 73. A second launch checks the panic
diagnostic and exit status.

## Graphics

Native programs draw through `xila/graphics.h` in C or
`xila_sys::graphics` in Rust. Both use the public Core graphics catalog.
An object handle is an opaque 32-bit integer. Zero denotes absence.
Call `xila_graphics_abi_information` or Rust's `graphics::check_abi`
before using graphics. Check the major version, minimum minor version
and required build features. See the [graphics interface](../../../../subsystems/graphics/README.md#call-executor)
for the record layout and feature bits.

`share/xila/example/window` has one program in C, C++ and Zig: a window with a button that
counts its clicks. Its `CMakeLists.txt` builds the C and C++ programs with the toolchain
file of the SDK. C++ needs `-fno-exceptions -fno-rtti -fno-threadsafe-statics`, because the
SDK has no C++ library. It has no `operator new` and no `__cxa_pure_virtual`. The
constructors and destructors of static objects run.

Zig 0.16 or later builds the Zig program: `zig translate-c` converts `xila/graphics.h`, and
the linker of the SDK links the object. Give the target with `-DZIG_TARGET`:

| SDK target | `ZIG_TARGET` |
|---|---|
| `x86_64-unknown-linux-gnu` | `-target;x86_64-freestanding-none` (default) |
| `thumbv7em-none-eabihf` | `-target;thumb-freestanding-eabihf;-mcpu=cortex_m4+vfp4d16sp` |
| `riscv32imac-unknown-none-elf` | `-target;riscv32-freestanding-none;-mcpu=generic_rv32+m+a+c` |

```sh
cmake --build build --target window_zig
```

Zig has no code generator for the ESP32-S3. The Zig program was not checked for the other
targets of the SDK.

The parent of a new object must be a window, a plain object (a tab page is
one), a card, a tile, a button, a list or an arc. Many other widgets keep
internal parts: the roller and the dropdown find their label by child index,
the textarea keeps its label by pointer, and the tileview and the calendar
treat every child as one of their parts. A create call with a parent of
another kind returns `XILA_STATUS_INVALID_ARGUMENT`. Tab pages, tiles and list
rows come from their own calls (`xila_graphics_tabview_add_tab`,
`xila_graphics_tileview_add_tile`, `xila_graphics_list_add_text`).

```c
#include <xila/graphics.h>

XilaGraphicsObjectHandle window, label;
if (xila_graphics_window_create(&window) != 0 ||
    xila_graphics_label_create(window, &label) != 0)
    return 1;
xila_graphics_label_set_text(label, "Hello");
```

Each C function returns zero on success or a signed 32-bit
`XilaStatus`. Each Rust function returns a `Result`. Scalar output
slots hold four bytes. `XILA_STATUS_INVALID_MEMORY` identifies an invalid
or overlapping output range. `XILA_STATUS_BUFFER_TOO_SMALL` writes the
required count in the separate `uint32_t` output. This count includes
the terminating NUL for strings. Keep the memory live for the duration
of the call, including any suspension.

Use `xila_graphics_window_pop_event` with `XilaGraphicsEventRecord` and
`XILA_GRAPHICS_EVENT_RECORD_VERSION`. Check the presence flags before using
the target, key or pointer fields. Sleep with `xila_time_sleep` when the
call returns `XILA_STATUS_END`.

How it works, and why raw `lv_*` functions are not exposed:

* One `XilaSystemTable` slot, `graphics_call(process, id, words, count, result)`, carries
  every call. The generated functions pack their arguments into words, so adding a
  call to Core adds no slot.
* Core's graphics executor runs the call under the graphics lock and keeps a
  per-process table of the objects the process created. A handle names one of them;
  an object that is not the process's is refused. When the process ends (`main`
  returns, `exit` or `xila_process_exit`), the host deletes every object it still
  owns, windows included, so nothing needs cleaning up by hand. The table lives in the
  process's host-owned state, not on its stack, so the same cleanup covers a task
  cancelled while suspended, and with it goes the task identity that file pickers act
  with.
* Raw LVGL functions would bypass both: they would not take the lock, and the objects
  they create would belong to nobody, so an exited or cancelled process would leak them
  and could corrupt the display by deleting an object another process owns. An `lv_*`
  compatibility layer can be built on top of this API later; it cannot be built
  beneath it.
* The graphics lock is awaited by suspending the process, like a file read, so a
  program that draws never blocks the other tasks. The first graphics call of a
  process allocates its table; a process that never draws pays one pointer.
* Native code is trusted, so pointers are read as they are; only strings and buffers
  are bounded by the executor's limits.

Core's `sdk/test/graphics` program builds a window with a button, a label, a checkbox
and a slider, reads properties back, packs a color, checks the refused cases and polls
for a click; the Linux loader test clicks it and checks the host deleted everything,
whether the program returned or called `exit`.

## How it maps onto the native ABI

* **No ambient authority.** Core's ABI takes a directory capability and a pointer plus
  a length for every path. The layer keeps an `int` file-descriptor table and a
  current-directory string, and resolves absolute paths against the *root capability*,
  which is `XilaStartup.root`. By default, it is the root directory of the system, so a
  path has the same meaning in the program and in the shell. The file permissions of the
  user are the limit. A launcher can confine the program to one directory
  (`executable::Launch::with_root`): `/` is then this directory, and no path leads out of
  it. A child of `posix_spawn` gets the root of its parent. A program without a root gets
  no filesystem authority, and its path calls fail with `EACCES`.
* **Current directory.** The first current directory is the value of the environment
  variable `Current_directory`, which the shell sets for each command. Without a shell,
  the host sets it to `HOME`. It is `/` if the variable is absent or is not an absolute
  path. `chdir` also changes the variable.
  `posix_spawn` adds the variable to an explicit environment, because a POSIX child
  inherits the current directory whatever its environment is. A program that removes the
  variable from its environment before its first relative path starts in `/`.
* **Home directory.** `getenv("HOME")` gives the home directory of the user. It is `/` in
  a confined program. The directory can be absent.
* **Descriptors.** Slots 0-2 are the startup streams; `close(0)` detaches without
  closing host-owned objects. The table is on the process heap: eight slots (8 bytes
  each on 32-bit targets) at first, doubling to at most 256.
* **Errors.** `errno` comes from one table keyed on `XilaStatus` wire values
  (`posix/status.c`). Unknown statuses become `EIO`.
* **Heap.** `malloc`, `calloc`, `realloc` and friends are the process heap
  (`xila_heap_*`); picolibc's own allocator is not built. Alignments above
  `XILA_HEAP_ALIGNMENT` fail.
* **Environment.** `getenv`, `setenv` and `unsetenv` use the process capability
  and see inherited or explicitly supplied launch values. Names and values
  follow the ABI's UTF-8 rules. `getenv` returns NULL for a missing name
  without changing `errno`. It can return NULL with `ENOMEM` if allocation
  fails or with `ENOMEM` or `EINVAL` if adoption of an assigned table fails.
  `setenv` honors its overwrite flag and `unsetenv` succeeds for an
  absent name. Mutations reject a NULL or invalid name with `EINVAL`.
  Without a process capability, `getenv` returns NULL and valid mutations fail
  with `ENOSYS`. Picolibc's `putenv` copies the assignment and calls `setenv`.

  Each lookup checks the ABI, so it sees direct ABI updates. The SDK keeps one
  NUL-terminated cached value per name. A lookup of that name that observes a
  changed or removed value can invalidate the earlier pointer, as can a POSIX
  mutation of the same name or process exit. Lookups and mutations of other
  names preserve the pointer. A long lookup may briefly allocate a buffer to
  compare with the cached value. The libc lock serializes the POSIX calls
  across coroutines. Coordinate same-name pointer use with those calls.

  `environ` (declared in `<xila/posix.h>`) points to a NULL-terminated array of
  `NAME=VALUE` strings. It reflects the launch environment and subsequent
  changes made by `setenv`, `unsetenv` and `putenv`. It starts empty if the program
  has no process capability. Treat the array and strings
  as read-only and coordinate iteration and assignments with POSIX accessors.
  A program may assign a different NULL-terminated table to `environ`, or
  assign NULL for an empty environment. With a process capability, the next
  environment accessor replaces the host environment and publishes an SDK-owned
  table. Entries without a nonempty name followed by `=` or with invalid UTF-8
  are skipped. For duplicate names the first valid entry wins. Keep the supplied array and strings
  alive until adoption succeeds. The program retains ownership of both.
  Coordinate adoption with direct task or ABI writes to the environment.

  The SDK retains one previous table after adoption. Save `environ` before
  assigning a temporary table and restore it before adopting another table.
  Restoring the retained table reinstalls its array as is, without UTF-8
  validation or duplicate removal, and retains the outgoing table. Writing your
  own pointers into slots of an SDK-owned array is unsupported.

  The SDK never returns an array it built to the heap once `environ` has
  exposed it. An array that leaves the environment loses its strings, reads as
  empty (`array[0]` is NULL) and joins a small pool that later tables reuse.
  Pooled arrays are never freed, so memory does not grow with the number of
  adoptions: it is bounded by the largest table, and at most three arrays per
  size class (the current table, the retained one and the one being built).
  Capacities are powers of two from four slots. On a 32-bit target, the three
  128-slot arrays a 64-entry table needs cost about 1.5 KB at worst, and the
  smaller size classes reached on the way add at most as much again. Restoring a table saved before
  the most recent adoption is therefore safe but not supported: the next
  accessor adopts whatever that array holds, which is empty unless a later table
  reused it, in which case it is that table's current contents. A mutation of
  the current table can invalidate saved pointers to its strings, and can change
  its entries in place or move them to another array. When `setenv` adds a name
  and the array has no spare slot, the entries move to a new array and the old
  one reads as empty. Restoring a table saved before that `setenv` then adopts
  that empty array: it empties the environment, the host's included. Removing the
  last entry leaves the current array in place with a NULL first slot.

  Compile with `<stdlib.h>` from the SDK. Its `getenv` declaration carries an
  asm-label wrapper that stops the compiler from assuming `environ` is unchanged
  across the call. A program that declares `char *getenv(const char *);` itself,
  or is built without the SDK's `include/posix` path, bypasses that wrapper, and
  the compiler may then fold comparisons on `environ` after `getenv`.

  To observe direct task or ABI changes, use `getenv` or enumerate through
  `xila_env_entry`.
  Referencing `environ` pulls in the archive member that overrides the SDK's
  hidden weak startup and accessor hooks. The startup hook builds the table
  before `main`. Each mutation reserves any needed memory before updating the
  host. Accessor-only programs retain the default hooks and use zero RAM for
  this table.
* **Process IDs.** `getpid` and `getppid` read the current and parent process IDs
  from the native process capability. A process adopted by the root task has
  parent ID zero. Without a process capability, `getpid` returns 1 and
  `getppid` returns 0. The SDK provides no user or group ID wrappers such as
  `getuid`, `geteuid`, `getgid`, `getegid`, `getgroups`, `setuid` or `setgid`.
* **stdio.** `stdin`, `stdout` and `stderr` are descriptors 0-2 through picolibc's
  buffered POSIX streams, each in its own object, so a program that never reads
  `stdin` carries neither its `FILE` nor its buffer. `stdout` is line buffered (128
  bytes by default; override with `-DXILA_STDOUT_BUFFER=n` when building the SDK);
  `stderr` is unbuffered, so each write reaches the host when it is made. `printf` and `scanf` are integer-only by default;
  configure with `-DXILA_PRINTF_FORMAT=double` (or `float`, `long-long`, `minimal`)
  to link picolibc's other variants. Floating point costs several KB of flash.
* **Coroutine-local libc state.** The SDK keeps `errno`, `strtok` and the
  `rand`/`random` seed in the calling coroutine. Other picolibc state that
  depends on ELF TLS, including `rand48`, `gmtime` and `localtime` result
  buffers and the implicit multibyte conversion state, remains process-wide.
  Use the reentrant variants or caller-supplied state when these calls span
  yields. Picolibc is built with `single-thread=false` and `stdio-locking=true`.
  Its global and per-stream locks are ABI mutexes. ELF TLS remains disabled.
  Applications serialize descriptor operations that share an underlying handle,
  changes to the working directory, and `fflush(NULL)` against open and close
  of streams.
* **Exit.** With no live workers, `exit` runs the `atexit`, `on_exit` and
  `__cxa_atexit` handlers in reverse order and flushes stdio. With live workers,
  it stops all peers, skips exit handlers, closes descriptors outside stdio,
  flushes streams it can acquire, then closes the descriptors backing those
  streams. Streams owned by a stopped thread skip the flush. `_exit` performs the
  descriptor sweep without handlers or flushing. Main returns through `xila_main`
  and a worker reports status through `xila_process_exit`. See the ABI README for
  resource lifetimes. Picolibc's own
  exit-time machinery is replaced because it cannot run here: its handler table runs from
  a `.fini_array` entry and its stdio flush registers itself from a constructor, and
  that flush also forgot each stream it flushed, so a program that called `fflush(NULL)`
  lost its later writes at exit. The build removes those archive members from `libc.a`
  (`DROPPED_MEMBERS` in `tools/sdk/build.py`) and the layer defines the replacements
  (`posix/onexit.c`, `posix/exit_flush.c`). Members are named exactly, per target:
  Arm's `interrupt.c.o` (vector table, no constructor) stays, x86-64's (an interrupt
  descriptor table set up by a constructor) goes. The SDK uses the same archives for
  loaded and linked applications. It checks their members for lifecycle sections such as
  `.init_array` and `.fini_array`. Loaded applications can provide their own lifecycle
  functions. The [loader README](../../../native_loader/README.md) describes when they run.
  `link-archive` rejects those sections in linked applications.
* **Stack protector.** The toolchain file builds without it, to save flash and RAM;
  objects compiled with `-fstack-protector`, `-fstack-protector-strong` or
  `-fstack-protector-all` link against `posix/stack_protector.c`, which defines
  `__stack_chk_guard` and `__stack_chk_fail`. The guard is seeded from `getentropy` by
  `xila_posix_initialize` (its lowest byte is NUL; if the host has no entropy a fixed
  value stays), before any protected function runs. On corruption the process writes
  `*** stack smashing detected ***` to descriptor 2 and ends with status 134 through
  `xila_process_exit`, like `abort`: no handler runs and no stream is flushed (the
  buffers may be corrupt), the descriptors are closed, and the coroutine is abandoned
  without returning through any of its frames. It does not use `_exit`'s `longjmp`,
  whose `jmp_buf` lives on the stack that was just smashed; only a host that grants no
  process capability falls back to `_exit(134)`. The host keeps the capability, the startup
  block and the stream behind descriptor 2 off the main thread's coroutine stack, so an
  overflow that stays inside that stack does not reach them. A worker thread's own state
  (its thread identifier and the pointer to its process group) lives in its record on the
  host's heap, not on the worker's coroutine stack, so the same holds for an overflow in a
  worker. An image
  that does not use the protector does not link the file. picolibc's own member seeds the
  guard from a constructor, so it is removed from `libc.a`.
* **Directories.** Reading a directory stream gives `d_ino` a stable nonzero 64-bit
  value (FNV-1a) derived from the directory's path and the entry's name (the iterator
  reports no inode; it is not `st_ino`). `open` of `/` or `.` read-only gives a directory
  descriptor (`fstat`, `openat` base); with write access, or `O_DIRECTORY` with write
  access, it fails with `EISDIR`.
* **Path escapes.** Relative `openat` lookup follows links and parent components
  within the open directory. An absolute link target or a lookup that leaves
  the directory fails with `EACCES`. This also applies to a descriptor of `/`: `open`
  follows an absolute link with the root directory of the system, but `openat` does not.
  Use `O_NOFOLLOW` to reject a final symbolic
  link with `ELOOP`. This flag also applies with `O_DIRECTORY`.

## POSIX subset

Provided: `open`, `openat`, `creat`, `close`, `read`, `write`, `pread`, `pwrite`
(positional I/O with the cursor preserved), `lseek`, `fsync`, `fdatasync`, `ftruncate`, `fstat`, `stat`, `lstat`,
`fstatat`, `statvfs`, `fstatvfs`, `mkdir`, `mkdirat`, `unlink`, `unlinkat`, `rmdir`, `rename`, `renameat`,
`opendir`, `readdir`, `rewinddir`, `closedir` (no `.` or `..` entries), `getcwd`,
`chdir`, `isatty`, `clock_gettime`, `clock_getres` (`CLOCK_REALTIME`,
`CLOCK_MONOTONIC`), `nanosleep`, `sleep`, `usleep` (not interruptible: there are no
signals), `time`, `gettimeofday`, `getentropy`, `getrandom`, the `malloc` family, C
`stdio`, `exit`, `_exit` and `abort`. Mode bits passed to `open` and `mkdir` are ignored.

Absolute paths start at the root of the program. Leading `..` components
at that root stay at the root. The virtual file system resolves subsequent
parent components after symbolic links. A lookup that would leave its
capability fails with `EACCES`. After `chdir`, `getcwd` can include a
symbolic link and the parent components that follow it. In a confined program,
a path that goes above the root after a named component, such as `/a/../../b`,
also fails with `EACCES`. With the root directory of the system, it stays at
the root. See
[decision 0395](../../../../documentation/decisions/0395-keep-the-posix-current-directory-as-a-path.md).

`stat`, `lstat`, `fstatat` and `fstat` fail with `EOVERFLOW` if a metadata
value does not fit the target's `struct stat`. The output stays unchanged.
`st_dev` identifies the mount that has the file, and is 0 for a pipe. Two paths
name the same file only when `st_dev` and `st_ino` are equal. Equal values do
not prove it, because a block device node and a character device node can have
the same `st_ino`.

`statvfs` and `fstatvfs` report the block size, the number of blocks and the
free blocks. The free space is an estimate, so handle `ENOSPC` from each write.
`f_files`, `f_ffree`, `f_favail`, `f_fsid` and `f_flag` are zero because the
host does not report them. The calls fail with `ENOTSUP` for a device, a pipe, a
socket, a volume without a fixed size, and on firmware without the
`volume_statistics` feature.

The descriptor table allocates the lowest free fd for `dup`, `open` and
`pipe`. `dup2` replaces a specific fd. File duplicates share their VFS cursor,
including across `read`, `write` and `lseek`. Directory duplicates share
the path capability's authority, and directory streams have independent
`readdir` positions. `fcntl` supports `F_DUPFD`, `F_DUPFD_CLOEXEC`,
`F_GETFD`, `F_SETFD`, `F_GETFL` and `F_SETFL`. The close-on-exec bit is
per descriptor. `F_GETFL` reports the access mode and supported status flags.
`F_SETFL` changes `O_NONBLOCK` and `O_APPEND` for file handles, including
every duplicate of the same opening. Directory descriptors report `O_RDONLY`
and reject `F_SETFL`.

`pipe2` accepts `O_NONBLOCK` and `O_CLOEXEC`. Pipes hold 512 bytes.
Writes of up to `PIPE_BUF` (512 bytes) are atomic. A nonblocking atomic write
returns `EAGAIN` without queuing bytes if the whole write does not fit.
Writes larger than `PIPE_BUF` can return a partial count even in blocking
mode, a deviation from POSIX. Blocked pipe writers have no FIFO fairness
guarantee. Core's pipe opening limit also applies to pipe duplicates.

`poll` supports read/write readiness, error, hangup and invalid descriptors.
Pipe output readiness requires space for an atomic write. A write-only
regular file reports output readiness when requested. Character devices
without a readiness probe always report the requested directions allowed by
the opening. Poll never waits for readiness on these devices. When the
fallback supplies every reported event, poll yields once before returning.
For example, polling a device and a pipe can report the device as readable
while the pipe is empty. A blocking read then waits on the device. Use
`O_NONBLOCK` and handle `EAGAIN` in a poll loop. Drivers should implement
precise readiness. Applications Terminal and the Platforms std console are
follow-ups. Negative descriptors are ignored. A poll wait snapshots its descriptors at
entry. Applications should coordinate closing or replacing a descriptor with
other threads that are waiting on it. `ioctl(fd, FIONREAD, &queued)` writes the
number of bytes queued in a pipe to an `int`. Other ioctl requests fail with
`ENOTTY`.

The SDK provides `pthread_create`, `pthread_join`, `pthread_detach`, `pthread_self`,
`pthread_equal`, `pthread_once`, stack and detach attributes, TLS keys with up to
four destructor passes, plain and recursive mutexes, condition variables including
timed waits, read-write locks, and `sched_yield`. Threads use the process's single executor, and only
the creator can join a worker. Blocking calls let peers run. Mutexes hand ownership
to queued lockers in arrival order.

The SDK defaults condition variables to `CLOCK_MONOTONIC`, including
`PTHREAD_COND_INITIALIZER`, so default deadlines work before UTC is synchronized.
Set `CLOCK_REALTIME` explicitly with `pthread_condattr_setclock` for UTC deadlines.
Workers can return a result or call `pthread_exit`, both of which run their TLS
destructors. Main ends the process by returning or calling `exit`. Calling
`pthread_exit` from main aborts at once, without running destructors. A `pthread_once`
routine that leaves its thread through `pthread_exit` leaves the control as if it had
never been called, so the next caller runs the routine. Worker cancellation is outside
this subset.

Read-write locks (`pthread_rwlock_*`): plain, try, timed (`CLOCK_REALTIME`) and clock
(`CLOCK_MONOTONIC` or `CLOCK_REALTIME`) read and write locks, `PTHREAD_RWLOCK_INITIALIZER`
and attributes. Readers are preferred, as in glibc and musl: a reader enters whenever no
writer holds the lock, so a thread can take the read lock again while it holds it, and a
steady stream of readers can keep a writer waiting. A thread that holds the write lock
gets `EBUSY` from a try call and `EDEADLK` from a blocking call. A thread that only
holds a read lock cannot upgrade it. A try write lock returns `EBUSY`, a timed write
lock can time out, and an untimed blocking write lock waits indefinitely. Processes
share no memory, so `PTHREAD_PROCESS_SHARED` fails with `ENOTSUP`.

Unnamed semaphores (`<semaphore.h>`): `sem_init`, `sem_destroy`, `sem_post`, `sem_wait`,
`sem_trywait`, `sem_timedwait` (a `CLOCK_REALTIME` deadline), `sem_clockwait`
(`CLOCK_MONOTONIC` or `CLOCK_REALTIME`) and `sem_getvalue`. A semaphore is an ABI mutex
and condition variable around its count, so blocked waiters let peers run and get their
units in arrival order. `SEM_VALUE_MAX` is `INT_MAX`, and a post beyond it fails with
`EOVERFLOW`. A deadline is checked only when the call would block. Processes share no
memory, so `sem_init` with a nonzero `pshared` fails with `ENOSYS`, and so do the named
semaphore calls `sem_open`, `sem_close` and `sem_unlink`.

### Processes: `posix_spawn` and `waitpid`

`posix_spawn` and `posix_spawnp` start a child through `xila_process_spawn`, and the
returned process identifier is the one the child reports with `getpid`
(`xila_process_child_id`).

- A task table that cannot take another task makes the spawn fail with
  `XILA_STATUS_OUT_OF_MEMORY`, and `posix_spawn` and `posix_spawnp` then return
  `ENOMEM`. Other failures, such as a failed allocation or a native image that is
  too large, report the same status.
- `posix_spawnp` searches `PATH` and has no default search path: without `PATH`, only a
  name containing a slash runs. An empty entry is the current directory.
- A child gets exactly three descriptors, its standard streams. File actions edit that
  view in order: `addopen`, `addclose` and `adddup2` work on descriptors 0 to 2.
  Closing a descriptor above 2 does nothing, because the child inherits none. Opening
  onto or duplicating onto a descriptor above 2 fails with `ENOTSUP`. A child left
  without one of the three streams fails with `EBADF`.
- A null environment array makes the child inherit the parent's environment. A non-null
  array, empty or not, is the child's whole environment.
- `POSIX_SPAWN_RESETIDS`, `POSIX_SPAWN_SETSIGMASK` and `POSIX_SPAWN_SETSIGDEF` are
  accepted and have no effect. `POSIX_SPAWN_SETPGROUP`, `POSIX_SPAWN_SETSCHEDULER` and
  `POSIX_SPAWN_SETSCHEDPARAM` fail the spawn with `ENOTSUP`. The scheduling attribute
  calls are not defined.
- `waitpid` with a positive `pid` waits for that child. `-1`, `0` and `-getpid()` wait
  for any child: with one child it waits for it directly, otherwise it polls with sleeps
  from 1 to 16 ms. `WNOHANG` is supported, `WUNTRACED` and `WCONTINUED` are accepted, and
  `wait` is `waitpid(-1, ...)`. A pid that is not an unreaped child gives `ECHILD`.
- The status holds the low 8 bits of the exit status: use `WIFEXITED` and `WEXITSTATUS`.
  There are no signals.

No POSIX call is left as a pending `ENOSYS` stub. Never provided: `fork` (it fails with
`ENOSYS`), asynchronous signals, general `mmap`.

### Sockets and name resolution

`<sys/socket.h>`, `<netinet/in.h>`, `<netinet/tcp.h>`, `<arpa/inet.h>` and `<netdb.h>`
provide `socket`, `bind`, `listen`, `accept`, `connect`, `send`, `recv`, `sendto`,
`recvfrom`, `shutdown`, `getsockname`, `getpeername`, `setsockopt`, `getsockopt`,
`getaddrinfo`, `freeaddrinfo`, `gai_strerror`, `inet_pton`, `inet_ntop` and
`inet_addr`. `read`, `write`, `close`, `dup`, `dup2`, `fcntl`, `poll` and `fstat`
(`S_IFSOCK`) work on socket descriptors. The calls use the network capability in
`XilaStartup.network` (see the ABI README). **A program has no network unless its
launch grants it**, with separate connect, listen and resolve rights. Without a
grant, `socket` fails with `EACCES`, and `getaddrinfo` can only answer numeric
hosts and `localhost`: a lookup returns `EAI_SYSTEM` with `errno` set to `EACCES`.
With some rights only, the call that needs a missing one fails with `EACCES`:
`listen`, or `bind` of a datagram socket, without listen; `connect` or a send
without connect; a lookup without resolve. A child gets at most its parent's
rights (`XilaSpawn.flags`).

A socket is an `AF_INET` or `AF_INET6` stream (TCP) or datagram (UDP) socket.
`socket` accepts `SOCK_NONBLOCK` and `SOCK_CLOEXEC` in its type. Each socket is a
record of 64 bytes (72 on 64-bit targets) on the process heap, shared by its duplicates: closing the
last descriptor closes the native object, and `O_NONBLOCK` set through `fcntl`
applies to every duplicate. An image that never creates a socket does not link the
socket code.

How the subset maps onto Core's network stack:

* **Ports.** Core assigns no port to a bind or a listener, so `bind` with port zero
  fails with `EADDRNOTAVAIL` and `listen` on an unbound socket with `EDESTADDRREQ`.
  An outgoing connection gets its local port from Core. An unbound datagram socket
  is bound, on its first send, to the unspecified address and a random port from
  49152 to 65535. Core does not report a port that another socket already uses.
* **Stream sockets.** Core binds and listens in one step, so `bind` records the
  address and `listen` checks it: an address that is not local fails there. A
  listener holds one pending connection and `accept` replaces it, so the backlog
  is ignored (`SOMAXCONN` is 1). `connect` ignores an address given to `bind`.
  `connect` always blocks, even on a nonblocking socket. `shutdown(SHUT_WR)` sends
  the end of the stream. A later `send` fails with `EPIPE`. There are no signals,
  so `SIGPIPE` is never raised. `shutdown(SHUT_RD)` makes `recv` return zero.
  Sends can be partial. Core's buffers are 1024 bytes in each direction.
* **Datagram sockets.** `connect` sets or, with `AF_UNSPEC`, clears the default
  destination, and the socket then receives only from that peer. A datagram larger
  than the buffer is truncated and its remainder dropped, as in POSIX. Core keeps
  one datagram queued in each direction.
* **Blocking.** Blocking calls suspend the calling thread and let peers run.
  `MSG_DONTWAIT` and `O_NONBLOCK` make `accept`, `send` and `recv` fail with
  `EAGAIN` when the socket is not ready. Only `MSG_DONTWAIT` and `MSG_NOSIGNAL`
  are accepted as flags. Others, `MSG_PEEK` included, fail with `EOPNOTSUPP`.
  `poll` reports a socket that is neither bound nor connected as never ready.
* **Addresses.** A socket keeps its family, as with `IPV6_V6ONLY`: an `AF_INET6`
  socket neither reaches nor hears IPv4 peers, and a connect to an IPv4-mapped
  address (`::ffff:a.b.c.d`) fails with `ENETUNREACH`. The unspecified address
  listens on every address of the socket's family, but on one network interface
  only: the first one that is available. `listen` fails with `ENETDOWN` without
  one (see the ABI README). A connection of the
  other family to a wildcard listener completes its handshake; the peer's first
  read or write then fails with `ECONNRESET` once the listener is polled or
  accepted. A send to the other
  family fails with `EAFNOSUPPORT`. Peer addresses are always reported in the
  socket's family. An IPv4 and an IPv6 wildcard bind of the same port do not
  coexist (see the ABI README). IPv6 scopes are not supported.
* **Options.** `SO_REUSEADDR`, `SO_KEEPALIVE` and `TCP_NODELAY` are accepted and
  have no effect. `getsockopt` also reports `SO_TYPE`, and `SO_ERROR` is always
  zero. Other options fail with `ENOPROTOOPT`.
* **Names.** `getaddrinfo` takes a decimal port as its service: there is no
  services database, so a name fails with `EAI_SERVICE`. There is no hosts file
  either. `localhost` and a null node are answered locally, and numeric hosts are
  parsed. Other names go to Core's resolver, IPv4 first for `AF_UNSPEC`. The
  canonical name is the node as given. `AI_V4MAPPED`, `AI_ALL` and
  `AI_ADDRCONFIG` have no effect: sockets keep their family, so an IPv4-mapped
  result would be unreachable. Without a socket type, each address gets a
  stream and a datagram result. `inet_pton` and `inet_addr` take only the
  dotted-decimal form with four parts and no leading zeros.

## Licences

picolibc is BSD-licensed; `COPYING.picolibc` (the licence of the exact release in
`sdk.json`) ships in every archive and must stay with redistributed binaries
that link `libc.a`. Core's own sources (crt0, stubs, the POSIX layer, the example)
are Apache-2.0 (`LICENSE-xila.md`). On Cortex-M and RISC-V the link adds the
GNU toolchain's `libgcc.a` (GPL with the GCC Runtime Library Exception); the SDK
does not redistribute it.

## Building the SDK

```sh
mise run sdk:build      # target/sdk/xila-sdk-<xila_version>-<target>.tar.zst
mise run sdk:verify     # build the example, assert the ELF contract, report sizes
XILA_SDK_TARGET=thumbv7em-none-eabihf mise run sdk:build ::: sdk:verify
XILA_SDK_TARGET=riscv32imac-unknown-none-elf mise run sdk:build ::: sdk:verify
```

`tools/sdk/build.py` downloads the pinned picolibc release (`picolibc_version` and
`picolibc_sha256` in `mise.toml`; a mismatching archive is never unpacked),
configures it with meson and ninja through `uv run`, compiles the SDK sources and
packs a deterministic archive. `tools/sdk/check_elf.py` asserts that an image is
`ET_DYN`, has no `PT_INTERP` or `PT_TLS`, carries the `XILA` ABI note, has no
`DT_NEEDED`, `DT_INIT`, `DT_FINI` or non-empty init/fini arrays, uses only the
machine's `RELATIVE` dynamic relocations, and (on RISC-V) defines no
`__global_pointer$`. On
Xtensa the link will use `-pie --no-dynamic-linker`, never `-static-pie`. The
build needs `clang`, `lld`, `llvm-ar`, `cmake`, `zstd` and, for Cortex-M and RISC-V,
the Arm GNU toolchain or `gcc-riscv64-unknown-elf`; CI installs them through mise
bootstrap packages. Only `sdk:verify` needs a recent CMake: it configures the examples
with `cmake --fresh`, a CMake 3.24 option, so `sdk:verify` needs CMake 3.24 or newer,
while CMake 3.20 is still enough to build applications with the shipped toolchain file.
The SDK only takes `libgcc.a` from the Arm package, but apt installs the
recommended newlib packages with `gcc-arm-none-eabi`: on a GitHub runner, the Arm part is then about a
607 MB download, instead of about 70.6 MB (about 568 MB on disk) for the two packages without them.
`mise run ci:packages-sdk-arm` therefore skips them on GitHub Actions runners only: when
`GITHUB_ACTIONS=true` it writes, after installing the other SDK packages,
`/etc/apt/apt.conf.d/90xila-no-install-recommends` (`APT::Install-Recommends "false";`, from
`mise.apt-no-recommends.toml`). That file stays in place and
applies to every later `apt install` on the machine, which is harmless on a throwaway runner. Anywhere
else the task changes no apt configuration and installs the recommended packages; to install only the
two required packages on your own machine, run
`sudo apt-get install --no-install-recommends gcc-arm-none-eabi binutils-arm-none-eabi`.

## Design decisions

- [0200. Build portable native applications outside the firmware](../../../../documentation/decisions/0200-native-application-portability.md)
- [0204. Generate the native interface from XilaSystemTable](../../../../documentation/decisions/0204-generate-the-application-abi.md)
- [0205. Load static position-independent images into executable memory](../../../../documentation/decisions/0205-load-static-position-independent-images.md)
- 0206. Reject lifecycle functions in the first loader (superseded by 0221; see the index)
- [0208. Build target-specific SDK archives with picolibc and a POSIX layer](../../../../documentation/decisions/0208-build-target-specific-posix-kits.md)
- [0209. Keep C library thread state in the coroutine](../../../../documentation/decisions/0209-keep-c-state-per-coroutine.md)
- [0210. Start native Rust support with no_std](../../../../documentation/decisions/0210-build-rust-executables-without-std.md)
- [0213. Run firmware-linked entries through the native process runtime](../../../../documentation/decisions/0213-run-firmware-linked-native-programs.md)
- [0214. Localize linked C archives and serialize each program](../../../../documentation/decisions/0214-localize-linked-c-archives.md)
- [0216. Map Xtensa executable and data addresses separately](../../../../documentation/decisions/0216-map-split-bus-xtensa-images.md)
- [0219. Build linked examples from the SDK archive](../../../../documentation/decisions/0219-link-packaged-sdk-examples.md)
- [0221. Run lifecycle arrays when the native entry declares support](../../../../documentation/decisions/0221-run-declared-lifecycle-arrays.md)
- 0222. Check RISC-V image extensions against the firmware target (superseded by 0335; see the index)
