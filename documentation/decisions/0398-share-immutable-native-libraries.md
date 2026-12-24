# 0398. Share immutable native libraries

- Status: Accepted
- Date: 2026-12-24
- Source: [Core #690](https://github.com/xila-project/core/issues/690)
- Crates: xila-native-loader, xila-executable, xila-abi-application
- Review trigger: A library requires writable static storage or a target can map private data at the same relative address in each process.

## Context

[0205](0205-load-static-position-independent-images.md) gives each static
position-independent executable its own mapping. Two processes that use the
same routines pay for the code twice. They must keep separate writable data.
On a target without virtual memory, a single instruction sequence that
addresses a fixed displacement from the program counter reaches the same
data in both processes.

## Decision

Keep static loading as the default. Gate library loading with
`shared_libraries`. The loader accepts trusted ELF shared objects (`ET_DYN`)
with a zero entry, a Xila version note, a versioned `DT_SONAME` and an
export note. Keep the executable entry check for applications. Require
position-independent code. Reject writable library segments, uninitialized
storage, native thread-local storage, interpreters and lifecycle functions.
Pass mutable state explicitly from each process. Keep the heap, C runtime,
startup block and coroutine-local state in the application. Do not link the
SDK startup objects into a library.

### Lookup and binding

Use the ordinary ELF dynamic symbols in the build tree to link consumers.
Install a second link with local definitions and a Xila note of type 3.
The descriptor contains sorted unsigned 64-bit identifiers followed by
virtual function addresses in the ELF word size. Infer the count from the
descriptor length. Use the ELF byte order. Hash the symbol name, one zero
byte and its decimal interface version with 64-bit FNV-1a. Start at version
`1`. The signature and provider do not enter the hash. Reject duplicate
names and collisions at generation time. Compare the full set of imports
and exports when building a package graph. The identifier selects a function.
It provides no authentication or type check.

Read `DT_NEEDED` in order. Resolve each function import in the direct
dependencies before the caller starts. Reject missing or ambiguous bindings,
cycles, data imports, unsupported relocation kinds and invalid offsets.
Bind every slot before memory finalization. Do not patch live code. Validate
the table order, size and each code address before publishing a mapping.
Use binary search. Keep the table in the mapping and discard the input file.

The platform supplies open directories controlled by root. Search the
installed package's private library directory first, then the system library
directory. The installer places verified libraries in the immutable package
generation. A system library sees only the system directory. Accept a single
file name, reject separators and dot components, and open beneath the directory
as in [0218](0218-confine-native-directory-capabilities.md). Check the file's
identity and library name on the open handle. Ignore the working directory,
environment and image search paths. Require root control of the file and
all ancestors. Apply [0048](0048-native-trust.md) to all providers.

### Lifetime

Own each mapping by reference count. Key reuse by installed identity,
generation, target and bound dependency generations. A process or open
handle holds a strong reference. A library holds its dependencies. The cache
must not keep an unused mapping alive. Hold provisional references in the
load future. Bound depth, count and total mapped bytes. On failure or
cancellation drop provisional mappings before their dependencies. Publish
only complete mappings. Release a running process's references after its
worker coroutines and suspended calls stop. Unmap a caller before dropping
its dependency references. Release the code store lease last.

Use explicit per-process initialization and cleanup calls in library clients.
Library constructors and destructors cannot own process state in a shared
mapping. Application lifecycle arrays follow [0221](0221-run-declared-lifecycle-arrays.md).
Cancellation cannot depend on a destructor running.

Gate the POSIX interface separately. Support local, eager `dlopen`, lookup
by name with `dlsym`, reference release with `dlclose` and one pending
`dlerror` per coroutine. A caller keeps the handle open while using a function
pointer. Do not enable a global namespace or lazy binding.

### Target limits and execution in place

- On Cortex-M keep the Thumb bit on function pointers and check the
  instruction address without it. Do not reserve a static base register.
  Clear the type of each function in the import library. LLD 19.1.7 reads an
  imported function type with address 0 as Arm-state code. It sends a tail
  call through a thunk that clears the Thumb bit, and the processor faults.
  Reject a typed import and this thunk in the linker, and a typed import in
  the loader.
  Exclude Armv6-M and Armv8-M Baseline, where LLD emits an Arm-state linkage
  table that faults on each call.
- On RISC-V keep the firmware global pointer. Reject relaxation against a
  library static base. Retain the architecture attributes.
- On Xtensa a literal relocation can write text even without `DT_TEXTREL`
  ([Core #701](https://github.com/xila-project/core/issues/701)). Exclude
  this target until the instruction and data aliases, literal fixups and
  processor-specific code can be checked. Do not assume hardware atomics
  work in external RAM ([Core #1382](https://github.com/xila-project/core/issues/1382)).
- For [Core #689](https://github.com/xila-project/core/issues/689) keep
  addresses relative to the installed image. A mapping can own a generation
  lease on immutable flash. Resolve address-dependent fixups at installation
  for a fixed placement. Reject remaining writes to flash on launch.

## Impact on the design priorities

Measured on 2026-12-24 at Core `c7ca907b` with Clang and LLD 19.1.7.
Compile `int library_function_00(int x) { return x; }` and consecutive
variants through the requested count with `-Oz -fPIC`. Link
`-shared -Bsymbolic --hash-style=gnu -soname libsample.so.1`. Compare
the sum of `.dynsym`, `.dynstr` and `.gnu.hash` with the same sections
after localizing all definitions and adding the export note. Include the
20-byte note header and name. Exclude padding between sections, the common
version note, code and dynamic tags. These are mapped bytes in RAM or flash.

| Target | Functions | ELF with GNU hash | Local symbols and split arrays |
|---|---:|---:|---:|
| Cortex-M4F | 1 | 96 | 88 |
| Cortex-M4F | 16 | 736 | 268 |
| Cortex-M4F | 64 | 2800 | 844 |
| x86-64 | 1 | 116 | 104 |
| x86-64 | 16 | 872 | 344 |
| x86-64 | 64 | 3320 | 1112 |

Each additional export costs 12 bytes on 32-bit targets and 16 bytes on
64-bit targets. One lookup hashes the name once and compares at most seven
identifiers for 64 entries. Processor time and the cost of a complete
dependency graph remain unmeasured.

## Alternatives and consequences

Standard ELF lookup preserves names and needs only one link. Its tables
use 1956 more bytes for 64 Cortex-M4F exports. A structure with an aligned
64-bit identifier and a 32-bit address can waste four bytes per entry.
Split arrays avoid padding. Static linking can cost less for small programs
or a single user. Keep that option and measure the final firmware before
enabling shared libraries on a board. This decision describes the target
contract. Each implementation must document the subset it accepts.

### When sharing saves memory

For two simultaneous clients, plan on more than 10 KiB of shared payload.
A 4 KiB payload needs four clients. Prefer static linking below these
values unless the loader is already present for another library.

On 2026-12-24 the Cortex-M4F size probe with static image loading used
177148 bytes of flash and 140 bytes of static RAM. Keeping the library
loader and one store raised these values to 185564 and 188. This costs
8416 bytes of flash and 48 bytes of static RAM.

Compile one Thumb function that reads a constant array of N bytes with
`-Oz -fPIC`. Link a client that calls the function with the object and
then with its shared library. For N of 1024, 4096, 8192 and 16384, the
mapped spans were N + 240 bytes per static client, N + 192 once per
library and 392 per shared client. Add one 48-byte cache entry and
44 bytes per client for the dependency vector and its four slots. The
library name stays in the mapping. For U concurrent clients, sharing
saves memory when `U * (N - 196) > N + 8704`. Two clients need more than
9096 bytes. The 10 KiB guideline leaves a small margin. This estimate
weights RAM and flash equally. It excludes allocator rounding, temporary
file buffers, stacks and installation storage. Measure the actual
application and the peak load memory before selecting a board.
