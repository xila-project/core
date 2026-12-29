# 0427. Start installed programs from store records

- Status: Proposed
- Open part: no board registers this format yet, and the installer checks (refusing record magic in `executables/` and reading records before retiring images) live outside Core.
- Source: [Core #689](https://github.com/xila-project/core/issues/689)
- Date: 2026-12-25
- Crates: xila-executable, xila-native-loader
- Review trigger: The hash at each start is too slow on a board, or a native program must start another installed program.

## Context

[0424](0424-relocate-native-images-during-installation.md) writes a relocated program to the code store. The signed ELF file is then not necessary, and a small board cannot keep both copies. `execute` starts files, so the bundle needs a file that selects the image. [0409](0409-start-installed-native-programs.md) decides which files may start native code.

## Decision

The program file of an installed package is a `StoredRecord` of 42 bytes in place of the ELF file: the magic `7f 58 43 53`, the format version, the generation, the digest suite and the digest of the stored image. The loader README gives the positions. `StoredNativeFormat` starts it. The feature `native-stored-executables` adds both. It is off by default.

- The record alone selects the image. The digest comes from the record and never from the store, so another image with the same generation does not start.
- The record in the bundle replaces the claim of 0424. The installer activates the image, writes the record in the staged bundle, then commits the bundle. An image is in use if the record of an installed bundle names it. After a power cut, the installer retires each native image without such a record. A second list of owners could disagree with the bundles.
- `execute` applies the rules of 0409 to the magic of the record, as it does for ELF. `native-dev` removes them for both.
- No checked image stays in RAM. Each start checks the complete digest and the ELF rules, then the process takes its lease.
- `StoredProgram` reports each error that a new installation corrects. Other errors stay in `Native`. A store that did not open gives an error at each start, and the firmware continues.
- The feature does not add a `NativeFormat`. Without one, the linker removes the RAM loader and `execute` refuses ELF files.
- Both formats share one function that makes the process and its task. `native_loader::Process` holds a program that is ready to run in three words. The task makes the large future from it in place.

## Alternatives that were rejected

- A cache of checked images. A start is correct without it. Four images of 76 bytes cost 304 bytes of RAM, and each update must remove its image from the cache.
- A method of `FormatHandler` that asks for the native rules. A handler that omits it would start native code from each file. The magic is sufficient, because each native handler checks it again.
- Keep the ELF file and find the image by its digest. This stores each program two times.

## Impact on the design priorities

Measured on 2026-12-25 with the size probe on Core `47923a91` with the changes of 0424, for `thumbv7em-none-eabihf` with Rust 1.100.0:

| Build | Flash (bytes) | Static RAM (bytes) |
|---|---:|---:|
| Default | 174808 | 140 |
| Code store | 179160 | 140 |
| Installed programs from RAM | 247812 | 196 |
| Installed programs from the code store | 252864 | 196 |

- Flash memory: with the feature off, the size does not change. The new handler with the code store costs 5052 bytes more than the RAM loader, of which 4352 are the store. The process runtime and the interface for native programs are the large part of both builds. The last build has no symbol of the RAM loader and none of the installation code.
- RAM: a start needs no copy of the program. The task of a program takes 288 bytes, for both formats.
- Flash reads: one start reads the length of the image plus 192 bytes, which are three reads of the journal record. The ELF checks read the headers and the relocation table again through the mapping. The host test measures this value.
- Processor time: not measured. The hash runs without a pause, so the other tasks of the executor wait for it. If this is too long, `Store::inspect` can use `Check::FirstUse`. A program then needs one hash after each boot, and no RAM.

## Consequences

- The original ELF file is not on the device. The store and the startup accessor must keep their addresses across firmware updates. Otherwise the user must install the package again.
- Limit: the first version has no trial for a native program, also not for a system program. The update commits the new bundle, and the installer then retires the previous image. A later change that adds a trial must keep the previous bundle with its record until the trial ends. The installer must then read the records of that bundle too.
- The installer can retire each image without an owner. If it does not know the records, it then retires each native image, also after a return to an older firmware. The installer must know them before a board uses this format. `xila::STARTS_STORED_PROGRAMS` shows if the feature is on, so that the build of the installer can check this.
- The installer must refuse each archive file in `executables/` that starts with the magic bytes of a record. The trust rule depends on it: otherwise a package can name or protect the image of another program.
- The feature enables `native_loader/install_stored_image`, because the loader accepts a relocated image only with it. The linker removes the installation code if the firmware does not call it.
- A start can read the record immediately before an update retires the image. It then fails with `StoredProgram`, and the next start uses the new image.
- A native program cannot start an installed program, as in 0409.
- All launches must run on the thread that uses the store. The constructor is unsafe for this reason.
- No board registers this format yet.
