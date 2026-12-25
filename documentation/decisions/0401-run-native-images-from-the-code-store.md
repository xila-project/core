# 0401. Run native images from the code store

- Status: Accepted
- Source: [Core #689](https://github.com/xila-project/core/issues/689)
- Date: 2026-12-24
- Crates: xila-native-loader, xila-code-store
- Review trigger: A package needs private writable storage, or an image must move in the store.

## Context

[0205](0205-load-static-position-independent-images.md) copies each program into RAM. [0400](0400-store-immutable-images.md) keeps a contiguous image in flash and gives a lease on it. The processor can fetch the program from there, but nothing can relocate the program at launch.

## Decision

Link the image at its final addresses. `StoredImage::open` checks it once after installation and once after each boot:

1. Check the complete digest.
2. Apply each ELF, version and lifecycle check of 0205.
3. Require each segment at the address where the store maps its file offset. Executable segments use the instruction address and other segments use the data address.
4. Reject writable segments and sections, zero-initialized storage and thread-local storage.
5. Validate each relocation as the loader does. Reject the image if the word does not hold its final value.

`StoredImage::start` takes a lease and does not repeat these checks. It shares the process preparation of the RAM loader. The process record owns the lease as it owns a RAM mapping: coroutines, workers and suspended calls stop, then the host state and the heap go, then the lease. The checked image itself holds no lease, so it does not delay the reuse of a retired generation.

The caller authorizes the generation under [0048](0048-native-trust.md). These checks find errors. They do not authenticate the image.

## Alternatives that were rejected

- Reject all relocations. Xtensa code loads each address from a relocated literal, so almost no Xtensa program could run.
- Accept `ET_EXEC`. This removes a check of 0205. A `-shared` link gives a fixed-address `ET_DYN` file.
- Copy the writable data of an image into RAM. Only Arm has a static base register for it (Core #689).
- Keep a lease in the checked image. An update would then need to find and drop each image first.

## Impact on the design priorities

Measured on 2026-12-24 with the size probe on `thumbv7em-none-eabihf` and Rust 1.100.0:

| Build | Flash (bytes) | Static RAM (bytes) |
|---|---:|---:|
| Base, and feature off | 172608 | 140 |
| Code store | 176640 | 140 |
| RAM loader | 213124 | 180 |
| Code store and RAM loader | 217156 | 180 |
| Code store, RAM loader and stored launch | 219604 | 180 |

The stored launch adds 2448 bytes of flash and no static RAM to the store and the RAM loader. When it was added, the shared launch code changed the size of the RAM loader by 16 bytes. The three rows with a loader include the process runtime.

`fixtures/stored.c` needs a RAM image of 484 bytes with the loader of 0205 and none from the store. This link uses the command of `fixtures/build.sh` with GCC for Cortex-M4F, `-Os` and `XILA_DATA_ALIGN=16`. The process record decreases from 504 to 496 bytes. Each running process saves 492 bytes. A checked image costs 76 bytes once, for all its processes. The saving grows with the size of the image. Processor time is not measured.

## SDK process state (Core #689)

Use the process group of [0209](0209-keep-c-state-per-coroutine.md). Main and workers get the same startup block through `__xila_current_startup`. A linked program calls it directly. A standalone program calls it through a XILA type 4 note. Its eight-byte descriptor holds the function pointer in the first native word. The RAM loader binds it before it seals the mapping. The stored linker script sets it at link time. Reject an address that differs from the firmware at open time. [0411](0411-give-the-startup-accessor-a-fixed-address.md) gives stored programs an address that does not move in a firmware update.

A shared pointer in the image would cost four bytes, require a write to flash and mix concurrent launches. Reserving a register would change the calling convention of every library. The note costs 28 bytes per image before alignment. On Cortex-M4F the accessor takes 42 instructions on the single-core path with interrupts enabled. The C state helper takes eight more, including the indirect call and two loads through `XilaStartup.sdk_state`. These counts come from disassembly. They are not cycle counts.

The size probe built the parent commit and this change in one environment on 2026-12-24. With `native_stored_image`, the feature set of the last row above, flash rises from 219500 to 219804 bytes (+304). With `native_loader`, the RAM loader row, it rises from 213028 to 213204 bytes (+176). Static RAM stays at 180 bytes in both. The totals differ from the table because the environment differs. The startup block includes the library capability and the address of a process-owned pointer. These three words add 12 bytes before padding when dynamic loading is off. The process record grows by 16 bytes to 512 for stored images and 520 for RAM images. Rust needs no additional allocation.

C startup allocates 72 bytes plus the linked streams and one 16-byte heap header. For `hello`, stdout and stderr add two file objects (88 bytes each on Arm, 96 on RISC-V) and 129 buffer bytes. This requests 393 bytes on Arm and 409 on RISC-V including the header, before allocator rounding. The process heap releases the record on exit or cancellation.

Measured on 2026-12-24 with Clang 22 at `-Os`, Rust 1.100.0 at `opt-level=s` with link-time optimization, and LLD. The first two columns of sizes sum the file bytes in `PT_LOAD` for the RAM link. The last column counts the entire stripped file at `0x82000`, including headers. Store allocation rounds up to erase blocks.

| Program | RAM link before (bytes) | RAM link after (bytes) | Stored file (bytes) |
|---|---:|---:|---:|
| Arm C | 17601 | 15717 | 16660 |
| Arm Rust | 1665 | 1737 | 2620 |
| RISC-V C | 19317 | 18113 | 19092 |
| RISC-V Rust | 1841 | 1921 | 2856 |

Both C links discard the fallback system table for calls outside a linked process. Rust now needs one relative relocation for the accessor slot on these targets. Neither stored example has `.data`, `.bss`, `.tdata` or `.tbss`. The C stream descriptor array uses 12 read-only bytes after relocation.

## Backend contract for a board

Supply `code_store::Backend`. Keep both mappings unchanged from `Store::open` until the last lease ends. After each erase and program, invalidate the cached copies of the range before the call returns.

| | ESP32-S3 | nRF52840 |
|---|---|---|
| Mapping | Before `Store::open`, write consecutive free entries of the flash MMU, one for each 64 KiB page. Start the region at a 64 KiB boundary of the flash. Do not use the entries of the firmware and the PSRAM | None. The flash is at address 0 |
| `execution_address` | `0x42000000 + entry * 0x10000 + offset` | Address of the region plus offset |
| `mapped` | `0x3C000000 + entry * 0x10000 + offset`. The instruction bus cannot read single bytes | The same address |
| Erase and program | 4096 bytes, and 4 bytes or more. Run from internal RAM and keep the other core and all interrupt handlers out of flash. Copy the source bytes to internal RAM first | 4096 bytes and 4 bytes. The processor stops during an erase |
| Cache | Invalidate both addresses with `Cache_Invalidate_Addr`. `esp-storage` does not do this after a plain write | Invalidate the instruction cache of the flash controller if it is on |
| Link | `EXECUTION_BASE` and `DATA_BASE` differ | Both bases are equal. Function addresses keep the Thumb bit |

`Writer::offset` gives the position of the image, so the linker needs it before the write. In an empty store, the first image starts 8192 bytes after the region, and each next image at the next 4096-byte boundary. This table comes from the vendor documentation and source. No board or emulator has run it.

## Consequences

- Programs can start during an installation. A writer borrows the journal only for each call. A flag excludes a second writer and a retirement until activation or drop. This costs 4 bytes of store state and 88 bytes of flash, or 160 bytes in the last build of the table.
- The SDK startup code can run from the store. User globals and optional modules that need writable storage still cause `WritableStorage`.
- A stored program has no shared libraries: an image that needs one is refused, and `dlopen` reports that dynamic loading is not available.
- An image runs at one address. The installer needs a separate relocation step to choose another.
- The host test backend maps the store file at the linked address and copies nothing. A host backend that cannot map must copy the bytes to that address before `Store::open`.
- Images without a section header table only have the segment checks for writable storage.
- The [GDB registration](0223-register-loaded-symbols-with-gdb.md) does not include stored images. Load their symbols from the linked file, which already has the run-time addresses.
