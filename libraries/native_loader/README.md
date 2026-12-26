# Native executable loader

The loader installs trusted static PIEs in contiguous executable RAM or PSRAM.
It checks the ELF header against the target, copies `PT_LOAD` segments, zeros
BSS and gaps, and applies relative `DT_REL` and `DT_RELA` relocations. On
Xtensa, a zero explicit RELA addend selects the in-place addend in the data or
instruction literal. The relocation can target an executable segment regardless
of the presence of `DT_TEXTREL`. The loader rejects interpreters, dynamic
dependencies, native ELF TLS, and symbol-based relocations.

An image must be an `ET_DYN` file with a `PT_DYNAMIC` segment, at most 32
program headers, and power-of-two segment alignments up to 64 KiB. Its
`e_flags` must match the target: Arm needs EABI version 5 and the target's
float ABI (hard on `eabihf`), and RISC-V needs the target's float ABI, with
RVC only if the target has the C extension, RVE only for the embedded ABI,
and no TSO. Other targets
require zero flags, except Xtensa, whose flags are not checked.

On RISC-V, the loader also reads `Tag_RISCV_arch` in `.riscv.attributes`.
The section is required. An image without it gives
`Error::MissingRiscvAttributes`, because the header flags do not give the
extensions that the code uses. Do not remove the section with `strip`, and do
not build with `-mno-riscv-attribute`. The loader rejects malformed attributes
and extensions that the firmware target does not enable. It checks extension
names independently of their version numbers. For example, an image that
requires atomics cannot run on `rv32imc`. The Xila firmware baseline includes
`zicsr` and `zifencei`.

The files `riscv_targets.txt` and `riscv_extensions.txt` define the extensions
of the firmware for each SDK target. The loader build script and
`tools/sdk/build.py` read the same files. The build script fails when the
extensions of a listed Rust target differ from `riscv_targets.txt`. The SDK
tool applies the same rules to linked images and, in `link-archive`, to each
input object.

### Xtensa configuration

An Xtensa image must keep its `.xtensa.info` section. The loader reads the
`Xtensa_Info` note before it allocates the image. It requires the firmware's
call ABI and literal mode. The ESP32, ESP32-S2 and ESP32-S3 firmware targets
use windowed calls (`ABI=0`) and PC-relative literals
(`USE_ABSOLUTE_LITERALS=0`). The assembler emits `ABI=1` for `call0`.

A missing section gives `Error::MissingXtensaInfo`. An invalid note gives
`Error::InvalidXtensaInfo`. A different call ABI or literal mode gives
`Error::IncompatibleXtensaConfiguration`. The loader and SDK read
`xtensa_targets.txt` for the expected values.

The section and ELF header flags carry no CPU model or instruction
requirements. The loader cannot check use of the floating-point unit or
other optional instructions. The SDK uses the compiler and runtime
libraries for the selected processor. Build every input for that processor,
including any prebuilt library or assembly code. An image from a different
Xtensa processor can pass the note check and still fail at run time.

The bare-metal Rust compiler used for the ESP32 and ESP32-S3 emits windowed
code but omits `.xtensa.info` from its objects. A standalone link of those
objects also omits the note. The SDK does not build Xtensa Rust applications.

### Constructors and destructors

The loader accepts preinitialization, initialization and finalization arrays
from the dynamic table or the corresponding ELF sections. When both are
present, they must describe the same array. Each relocated function pointer
must be nonzero and point into an executable segment. A zero entry gives
`Error::InvalidLifecycleEntry`. The loader rejects legacy `DT_INIT` and
`DT_FINI` functions. When removing the section header table of a non-RISC-V
image, set both `e_shoff` and `e_shnum` to zero. A RISC-V image needs its
section header table. Inconsistent table metadata gives
`Error::InvalidSectionHeaders`.

The SDK entries install the ABI on the process coroutine, then run
preinitialization and initialization in ascending order. The POSIX entry
also initializes the POSIX state first. A normal return from `main` or a call
to `exit` runs registered exit handlers, then finalization in reverse order,
then flushes standard I/O. A call to `exit` from a constructor runs the whole
finalization array, even if some constructors have not run. With live worker
threads the POSIX entry skips exit handlers and finalization. `_exit`,
abort and cancellation skip finalization.

The direct C shim and Rust entry run finalizers after the application function
returns if no worker threads are live. A direct call to `xila_process_exit`
or a Rust panic in `panic_abort` skips finalization. The SDK entries require
the full `XilaStartup` layout.

A custom `_xila_start` that supports these arrays must emit an empty `PT_NOTE`
record named `XILA\0` of type 2. Without this record, non-empty arrays give
`Error::MissingLifecycleNote`. Check `XilaStartup.size` before reading
`lifecycle`. When present, call its `run` callback with the lifecycle pointer
and flags: zero after runtime initialization, `XILA_LIFECYCLE_FINALIZE` on normal
exit. Call each phase at most once. Another flag runs no function and returns
`XILA_STATUS_INVALID_ARGUMENT`.

`link-archive` rejects lifecycle sections in applications linked into the
firmware with `native-linked`. Those sections could run at firmware startup
outside the application's coroutine. Initialize and finalize linked
applications in their own entry point.

## Building an image

C applications normally use the [SDK](../abi/application/sdk/README.md), which wraps
everything below in a CMake toolchain file. To link by hand, use the
[linker script](../abi/application/sdk/rust/xila-sys/xila-static-pie.ld) and define the C entry
`int32_t _xila_start(const XilaStartup *startup)`. The entry receives borrowed
[application ABI capabilities](../abi/application/README.md). Emit a
`PT_NOTE` record named `XILA\0` of type 1 with a four-byte descriptor in ELF
byte order: the Xila version the image was built for, with the major version in
its high 16 bits and the minor version in its low 16 bits. The loader compares
it with the running version (`xila_version::RUNNING`) by the rule of
`xila_version::compatible`, which mirrors `xila_package_manifest::compatible`:
before 1.0 the minor versions must be equal (an image for 0.1 runs on every
0.1.z and is refused on 0.2); from 1.0 the majors must be equal and the running
minor at least the image's (an image for 1.3 runs on 1.3 and 1.9, not on 1.2 or
2.0). Any other image fails with `Error::IncompatibleXilaVersion`, which names
both versions. The [fixture](fixtures/start.c) shows how to take the version
from the C header.

Link with `-fPIE -pie -nostdlib` and
`-Wl,--no-dynamic-linker,-Bsymbolic,-z,max-page-size=16`. On RV32, also pass
`-mno-relax` and `-Wl,--no-relax` to preserve address calculations independent
of the firmware's `gp`. The script places Xtensa literals before instructions.
Adjust `XILA_DATA_ALIGN` where the memory backend requires permission
boundaries larger than 16 bytes. Custom linkers must preserve the relative
virtual addresses of the loadable segments.

The Linux regression test compiles its C ELF separately with
`sh fixtures/build.sh <output>` from this directory. The fixture reads and
writes through `startup->system_table`, like every native application. Run
`mise run test:native-loader` from the repository root. The 32-bit ELF parser
is tested on the host through stand-in Arm and RISC-V targets.

A program can declare the usable bytes of its stack in an optional note `XILA\0` of type
5 with a four-byte descriptor in ELF byte order. `LoadedImage::stack_size` and
`StoredImage::stack_size` return the value. The caller allocates the stack.
`NativeFormat` and `StoredNativeFormat` apply the limits of the board: their stack size is
the default and the maximum, and `with_maximum_stack_size` permits more. See the
[application guide](../abi/application/sdk/README.md#declare-the-stack-size).

The loader reads these types of `XILA\0` notes:

| Type | Contents |
|---|---|
| 1 | Xila version |
| 2 | The entry supports lifecycle arrays |
| 3 | Export table of a shared library |
| 4 | Slot for the address of the startup accessor |
| 5 | Stack size |

Another type below `0x8000_0000` fails with `Error::UnknownAbiNote`, which gives the
type. Such a note can change how the host must start the program, and an older firmware
must not ignore it. The loader ignores an unknown type from `0x8000_0000`. Use this
range only for a note that a host can ignore without a change of the behaviour of the
program. The loader ignores notes with other names.

## Immutable shared libraries

Enable `shared_libraries` on `xila-native-loader`, `xila-executable` or
`xila`. It is off by default. `LoadedImage::load` still loads static
images only. On the executable and facade crates the feature enables
`native-executables`. On the loader crate the feature has no effect for a target
that cannot run native images. Use `LibraryStore::load` directly or attach
the store to `NativeFormat::with_libraries`. Provide a critical section that excludes
other cores. The store and its memory backend must live for the lifetime
of the firmware.

Prefer static linking for a single user or small libraries. On Cortex-M4F
the loader costs 8416 bytes of flash and 48 bytes of static RAM in the
native size probe. Budget more than 10 KiB of shared code or constants
for two simultaneous clients. A 4 KiB library needs four clients in the
measured example. See decision 0398 for the assumptions.

Use one store per immutable installation generation. Keep the system and
optional private package directory under root control. Use absolute paths
without symbolic links. The directories must exist. Supply no package
directory for a package without private libraries. The loader pins the
directory, checks every component and checks each open file. Only a missing private file permits
fallback to the system directory. System libraries see only that directory.
Install updates in a new generation with a new store. Never replace a live
store's files. A separate store has a separate cache.

A library must have a zero entry, a matching versioned file name and
`DT_SONAME`, and the SDK export note. The loader binds function jump slots
in the order of `DT_NEEDED` before it finalizes memory. Keep the dynamic
symbol section header. Use the SDK link commands in the
[application guide](../abi/application/sdk/README.md#building-an-immutable-library).
There is no support for data imports, library constructors or destructors,
writable library segments, ELF thread-local storage or Xtensa libraries.
An application owns its writable data and passes it to library functions.

The store limits each load to eight nested libraries and sixteen direct
dependencies per image. The library byte limit covers file buffers and
mapped spans for new libraries in one request. It excludes cached mappings,
allocator overhead, bookkeeping and pending file operations. The application
has its own image limit. The last user releases a mapping before it releases
its dependencies. Cancellation drops pending reads and provisional leases.

The separate `dynamic_loading` feature includes `shared_libraries`.
It defaults to off. Images loaded through a store receive a process
handle table for the [POSIX interface](../abi/application/sdk/README.md#open-a-library-at-run-time).
The table holds a lease for each open handle. The process owner drops it
after all workers stop. A suspended open owns its name and pending files.
It never borrows the handle table across a suspension.

See [decision 0398](../../documentation/decisions/0398-share-immutable-native-libraries.md).

## Running from the code store

The `stored_image` feature runs a program from a [code store](../code_store/README.md)
image without a copy of its code in RAM. It is off by default. The facade feature is
`xila/native_stored_image`.

1. Link the program at the addresses of its extent with the
   [stored linker script](fixtures/stored.ld). Set `EXECUTION_BASE` and `DATA_BASE`,
   and keep `max-page-size=16`: a larger value can move the start of the image. The
   [example](fixtures/stored.c) needs no writable static storage. For Cortex-M4F:

   ```sh
   arm-none-eabi-gcc -mcpu=cortex-m4 -mthumb -mfpu=fpv4-sp-d16 -mfloat-abi=hard -std=c11 -Os \
     -fPIC -ffreestanding -nostdlib -shared -fvisibility=hidden \
     -Wl,-z,notext,-Bsymbolic,--no-dynamic-linker,--build-id=none,-z,max-page-size=16 \
     -Wl,--defsym=EXECUTION_BASE=0x82000,--defsym=DATA_BASE=0x82000 -T fixtures/stored.ld \
     -I ../abi/application/include fixtures/stored.c -o stored.elf
   ```

   For ESP32-S3, use `xtensa-esp32s3-elf-gcc` without the `-m` options, and for example
   the bases `0x42012000` and `0x3c012000`.

   For the C or Rust SDK, also pass `--defsym=XILA_CURRENT_STARTUP=<address>`
   to the linker. Use the [fixed address of the board](#fixed-startup-accessor).
   Set the low bit for Thumb. The loader reports `StoredRelocation` for another
   address. A RAM image gets its pointer from the loader before execution.
2. Install the file with `code_store::Store`.
3. Call `StoredImage::open`. It checks the digest and the ELF rules. Keep the result for
   the next launches. The [handler of installed programs](#start-an-installed-program)
   is an exception: it opens the image at each start.
4. Call `StoredImage::start` for each process. Poll the future on a task, or drop it
   to cancel the program.

| Error | Reason |
|---|---|
| `WritableStorage` | The image has writable or zero-initialized static storage |
| `ThreadLocalStorage` | The image has native thread-local storage |
| `StoredPlacement` | The image is linked for another address |
| `StoredRelocation` | A relocated word does not hold its final value |
| `Store` | The generation is retired or damaged, or the storage failed |

Each process owns a lease on the image. A retired generation starts no new process, and
its storage stays in use until the last process ends. The backend must map the store for
data access and for instruction fetch.
[Decision 0401](../../documentation/decisions/0401-run-native-images-from-the-code-store.md)
gives the contract for each board. The host test maps the store file at the linked
address.

### Install in a free extent

Enable `install_stored_image` or `xila/install_native_image`. Both are off by
default. Use [the SDK link command](../abi/application/sdk/README.md#link-a-program-for-installation-in-the-code-store)
for a program with one address space. Set both bases and the startup accessor
to zero. Sign the ELF file after stripping it.

1. Authenticate the package, file size, target and native publisher.
2. Read the first 256 bytes. Call `prefix_size` and complete the prefix in
   a mutable buffer. Reject a length above the available buffer. The upper
   limit is 4096 bytes.
3. Call `Installation::begin` with that prefix. It checks the headers, notes,
   segments and table before the first erase. It writes the board accessor
   into the type 4 note. Keep the buffer until verification.
4. Call `write` with the remaining bytes in order. Use multiples of 16 bytes
   except for the last chunk. Each call changes the buffer in place.
5. Call `verify` with the authenticated digest of the original file. It checks
   the source, flash readback and the mapped ELF, including section permissions.
   Drop the installation on any error. Record a permanent refusal against the
   authenticated file and firmware to avoid retries on every package command.
6. Call `activate`. Write the generation and the returned digest as a `StoredRecord`
   in the staged bundle, then commit the bundle. After a power cut, retire each native
   image that no committed record names.

Keep the section headers. The loader uses them to detect writable sections
and incomplete relocation tables. Treat `SourceDigest` and invalid ELF or ABI
errors as permanent for the same file and firmware. Retry `Store(Digest)`
after a flash readback failure. Retry `StoredPlacement` at another extent
when the segment alignment exceeds 4096 bytes.

Only relative relocations with symbol index zero are supported. Each target
must be word-aligned, follow the prefix and precede the next target.
See [decision 0424](../../documentation/decisions/0424-relocate-native-images-during-installation.md)
for recovery and resource limits.

### Start an installed program

Enable `xila/native-stored-executables` and add a `StoredNativeFormat::registration()`
entry to `ExecutableContext.formats`. The program file in the bundle is then not an ELF
file. It is a `StoredRecord` of 42 bytes, which names the image:

| Bytes | Field |
|---|---|
| 0 to 3 | `7f 58 43 53` (`\x7fXCS`) |
| 4 | Format version, 1 |
| 5 to 8 | Generation, little-endian |
| 9 | Digest suite, 1 for SHA-256 |
| 10 to 41 | Digest of the stored image, not of the signed ELF file |

`execute` applies the [rules for ELF files](#platform-registration) to a record: only
root can change the file and its path, and set-user-ID is refused. `native-dev` removes
the rule for the path. The feature does not need a `NativeFormat`. Without one, the RAM
loader is not linked and `execute` refuses ELF files.

| Error of `execute` | Reason |
|---|---|
| `PermissionDenied` | The rules refuse the file, or no handler is registered |
| `StoredProgram` | The record or the image is missing or damaged, or the image does not match the firmware address. Install the package again |
| `Native(Store(Storage))` | The store did not open, or the storage failed |
| `Native` with another error | The image is not valid for this firmware, or memory is not sufficient |

Each start reads the complete image one time to check its digest, then checks the ELF
rules. No data of the image stays in RAM.
[Decision 0427](../../documentation/decisions/0427-start-installed-programs-from-store-records.md)
gives the reasons and the measurements.

### Fixed startup accessor

A stored SDK program holds the address of `native_loader::startup_accessor`. This
function only jumps to `__xila_current_startup`. It is alone in the input section
`xila_startup_accessor`, which exists only with the `stored_image` feature.

The linker script of the board must place this section at the same address in each
firmware build and in each firmware slot. If it does not, the programs still run with
this firmware, but a build that moves the function refuses them. A change of the address
in the board layout requires a new link for fixed programs. Reinstall movable
programs from their original signed files.

If the slots run at different flash addresses, place the section in RAM at a fixed
address. This costs its size in RAM.

For a Cortex-M board with `cortex-m-rt`, add this to the board linker script. Select an
offset after the vector table:

```ld
SECTIONS {
  xila_startup_accessor ORIGIN(FLASH) + 0x200 : { KEEP(*(xila_startup_accessor)) } > FLASH
} INSERT AFTER .vector_table;
_stext = ORIGIN(FLASH) + 0x220;
ASSERT(SIZEOF(xila_startup_accessor) <= 0x20, "The startup accessor exceeds its space");
```

With `FLASH` at `0x08000000`, link the programs with `XILA_CURRENT_STARTUP=0x08000201`.

On the Espressif chips, the size of the read-only data moves the code in flash. Place the
section in instruction RAM, before each section of variable size. On Xtensa, place the
literals (`xila_startup_accessor.literal`) before the function, in a space of constant
size, so that they do not move it.

The SDK gets the system table and capabilities from the calling coroutine.
C startup allocates the POSIX record, the state of `getopt` and the standard streams on
the process heap. User globals and optional library state such as `environ` and the
stack protector guard still prevent execution from the store.

To check the stored SDK examples, build the C SDK for `thumbv7em-none-eabihf` or
`riscv32imac-unknown-none-elf`. Then run the task with the same target. Without `XILA_SDK_TARGET`, the
task checks `thumbv7em-none-eabihf` and `riscv32imac-unknown-none-elf`. The
continuous integration runs it in each of these SDK jobs. The test uses example
firmware addresses. It checks the ELF files without executing target
instructions.

```sh
XILA_SDK_TARGET=riscv32imac-unknown-none-elf mise run sdk:build
XILA_SDK_TARGET=riscv32imac-unknown-none-elf mise run sdk:stored-hello
```

## Platform registration

Enable the `native-executables` feature and add a `NativeFormat::registration()`
entry to `ExecutableContext.formats`. Core then starts the programs of installed
packages, at `/applications/bundles/<package>/executables/<program>`, if root alone
can change them ([decision 0409](../../documentation/decisions/0409-start-installed-native-programs.md)).
The `native-dev` feature also starts each other ELF file that the user can execute.
Use it for development only. The handler takes an executable-memory backend,
a file size limit, an image size limit, and a coroutine stack size. Core
rejects raw ELF execution by default and refuses native setuid files. The
platform can register its own `*b"\0asm"` handler for Applications Wasm. Existing
mounted executables use their control command. Contexts constructed with
`ExecutableContext::new` start with an empty format table. Add `formats: &[]`
when migrating literal initializers that do not use file-format dispatch.

Callers loading trusted bytes directly can use `LoadedImage::load` and
`LoadedImage::spawn`. These employ the same entry convention and grant only
supplied capabilities. The file handler passes the standard streams and
arguments, a process capability (`XilaStartup.process`, which lets the program
spawn, wait, exit and use its environment: see the ABI README) and, for a
program that a native process spawned, its explicit environment and root
directory. Set `Startup.process` to make a program a process; without it the
program is started like a linked one, with no process capability. A spawned
program's environment replaces the copy its task made of its parent's before
the entry runs. The task future, not the coroutine stack, owns one allocation
that holds the `LoadedImage` handle, the process `XilaHeap` granted through
`startup->heap` and the host state: the `XilaStartup` block, the process
capability and the launch name, arguments and startup streams they point into, and the
registry of the files, directories, listings, children and sockets the program opened.
The image bytes stay in the platform's `ExecutableMemory`, which the handle releases, and
the C heap's blocks are separate allocations the `XilaHeap` tracks: neither is
part of it. On `thumbv7em-none-eabihf`, the default loader features use
512 bytes for the process record. The lifecycle record adds 28 bytes to the
image handle and a 4-byte pointer to the host state. The measured process
allocation grows by 24 bytes after padding. The launch name and argument
strings are allocated separately. The coroutine entry receives only a
pointer to it, so a program that overruns its own frames cannot damage the state
`xila_process_exit` and the SDK's heap and standard error access depend on, and
the host can reach everything the program holds whatever the coroutine was doing.

The allocation is released when the program returns, exits or is cancelled, and in
that order on every path: the coroutine is dropped first, then the state is released,
then it and the allocation are freed. Dropping the task future of `LoadedImage::spawn`
(or the future of `LoadedImage::start`, which runs the program on the calling task)
while the program is suspended cancels it. Stackful discards its frames, frees its
stack and drops the cancellable futures it was suspended on; the loader then closes
every handle the program still held, its startup streams and its root directory,
deletes its graphics objects (and with them the task identity file pickers act with),
frees its arguments and unmaps its image. A program that never started, a spawn the task
manager refused and an allocation that failed release the same things. Nothing is
leaked on any of these paths, and a program that returns without closing its files has
them closed. A program cancelled while a close waits for the network stack's lock loses
that one UDP socket: see the ABI README's *Ownership and cancellation*.

The platform implements `ExecutableMemory`, including cache synchronization
and executable permissions appropriate to its hardware
([Platforms #115](https://github.com/xila-project/platforms/issues/115)).
The loader recognizes Xtensa ELF images and builds its coroutine backend for
Xtensa. [Core #795](https://github.com/xila-project/core/issues/795) is closed.
Its emulator test did not run a native program. The issue records no loader
test result on Xtensa hardware.

Image size is the contiguous virtual span including BSS, gaps and alignment
padding. The raw-file handler holds the original file buffer until installation
finishes. Running adds the configurable coroutine stack and 64-byte guard,
the stackful control allocation, and the normal task and startup allocations.

## GDB symbol registration

Enable the `gdb-jit` Cargo feature on `xila` or `xila-executable`. It also
enables `native-dev`. Direct users can enable `gdb-jit` on
`xila-native-loader`. The feature is off by default. The platform must supply
a `critical-section` implementation that excludes other cores when applicable.

Use a firmware ELF that retains `__jit_debug_descriptor` and
`__jit_debug_register_code` and an application ELF that retains `.symtab`.
Load the firmware ELF in GDB and connect to the target through the GDB server.
Set `set breakpoint pending on`, then use `tbreak <function>` before you
launch the application. For a bare-metal target, the server must support
breakpoints at the firmware notification hook and reads of the descriptor,
the entries, and their symbol files. Software breakpoints in loaded code
require writable code memory. If you attach after a load, GDB can read the
entries for images that are still mapped.

After relocation and memory finalization, the loader builds a compact symbol
file from the original ELF. It keeps sections that map into the image and
sized function and object symbols defined in them. It rewrites symbol section
indices and copies only the names of retained symbols into the symbol string
table. It sets runtime addresses from the instruction or data alias of the
mapped segment. The symbol file uses ELF sections without file contents to
describe the mapped image. It omits mapping symbols, source lines and unwind
information. If the loader cannot produce or allocate a symbol file, the
image still loads.

The image owns the registration and symbol file. The loader removes the entry
and notifies GDB before it frees the symbol file and releases the executable
mapping. Registration and removal use the same critical section. See the
[GDB JIT interface](https://sourceware.org/gdb/current/onlinedocs/gdb.html/JIT-Interface.html).

To load symbols manually on a unified-address target, read the allocation
base with `LoadedImage::base()` and run `add-symbol-file <elf> -o <base>`.
The supplied linker script links at address zero. On split-bus platforms,
the instruction and data aliases have separate addresses for the same
allocation. Pass the runtime section addresses with
`add-symbol-file <elf> <text-address> -s <section> <address> ...`.

### Measurement on `thumbv7em-none-eabihf`

On Rust 1.97.0, a release link that calls `LoadedImage::load` and drops the
result used 5,147 more bytes of flash with the feature enabled. This is the
change in the combined `.text`, `.rodata`, `.ARM.exidx`, and initialized
`.data` sections in a minimal link without link-time optimization. The
descriptor uses 16 bytes of static RAM. The image handle increases from
56 to 60 bytes. Each registration uses one allocation for a 24-byte entry
and the symbol file.

These Thumb SDK programs were built with CMake `MinSizeRel` and Clang 22.1.8.
The registration heap includes the 24-byte entry and excludes allocator
overhead. The loader copies no executable or data section contents into it.

| Program | Symbol file (bytes) | Registration heap (bytes) |
|---|---:|---:|
| `hello.elf` | 10,610 | 10,634 |
| `graphics.elf` | 9,562 | 9,586 |
| `threads.elf` | 13,548 | 13,572 |

### Linux batch test

Run `mise run test:native-loader` to build the SDK, run the normal loader
tests with the feature off, and run the registration test with the feature
on. The registration test checks symbol addresses and the descriptor through
return, explicit exit and cancellation.

The debugger check ran on Linux x86-64 with GDB 16.3. OpenOCD, probe-rs and
Cortex-M, RISC-V and Xtensa hardware sessions remain unverified. Run the
ignored test to check GDB on Linux. It reports a skip if GDB is absent.

```sh
cargo test --locked -p xila-executable --features gdb-jit --test sdk \
  -- stops_in_sdk_image_with_gdb --ignored --exact --nocapture
```

## Design decisions

- [0200. Build portable native applications outside the firmware](../../documentation/decisions/0200-native-application-portability.md)
- [0205. Load static position-independent images into executable memory](../../documentation/decisions/0205-load-static-position-independent-images.md)
- [0206. Reject lifecycle functions in the first loader](../../documentation/decisions/0206-reject-static-image-initializers.md)
- [0212. Keep native process resources outside suspended call frames](../../documentation/decisions/0212-own-native-resources-outside-call-frames.md)
- [0213. Run firmware-linked entries through the native process runtime](../../documentation/decisions/0213-run-firmware-linked-native-programs.md)
- [0216. Map Xtensa executable and data addresses separately](../../documentation/decisions/0216-map-split-bus-xtensa-images.md)
- [0218. Confine native lookups to the open directory capability](../../documentation/decisions/0218-confine-native-directory-capabilities.md)
- [0221. Run lifecycle arrays when the native entry declares support](../../documentation/decisions/0221-run-declared-lifecycle-arrays.md)
- [0222. Check RISC-V image extensions against the firmware target](../../documentation/decisions/0222-check-risc-v-image-extensions.md)
- [0223. Register relocated image symbols through the GDB JIT interface](../../documentation/decisions/0223-register-loaded-symbols-with-gdb.md)
- [0225. Give each native process its own heap](../../documentation/decisions/0225-give-each-native-process-its-own-heap.md)
- [0401. Run native images from the code store](../../documentation/decisions/0401-run-native-images-from-the-code-store.md)
