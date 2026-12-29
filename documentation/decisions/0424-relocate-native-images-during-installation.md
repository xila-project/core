# 0424. Relocate native images during installation

- Status: Proposed
- Open part: the claim and trial rule was replaced by 0427, and the installer permanent-refusal and retry policy lives outside Core.
- Source: [Core #689](https://github.com/xila-project/core/issues/689)
- Date: 2026-12-25
- Crates: xila-native-loader, xila-code-store
- Review trigger: A split-bus target needs movable images, or the prefix exceeds one store granule.

## Context

[0400](0400-store-immutable-images.md) assigns the first free extent. A running
program keeps its extent during an upgrade. [0401](0401-run-native-images-from-the-code-store.md)
requires a link at the address of the extent. One link cannot satisfy both placements.

## Decision

Use the ELF relocation table as the only description of the words to change.
Link an immutable program at zero. Put the notes, relative relocations and
dynamic section before the first target. Align the end of this prefix to
16 bytes. Limit it to 4096 bytes to bound memory and work on untrusted input.
Accept one table, REL or RELA. Require ordered, distinct, aligned targets.

Reserve the file length. Before the first erase, check the program headers,
mapping, version note, relocation types, target ranges and explicit addends.
Keep the headers and table unchanged. Bind the type 4 note to the local
startup accessor. Add the extent address to each addend. On Arm, read the
addend at the target. On RISC-V, read the explicit addend from the table.
Write each chunk once. Check sections, attributes, lifecycle arrays and the
relocated words on readback. A shortened dynamic table must not omit an
allocated relocation section. Only the linker knows which constants are pointers.
The loader cannot infer a relocation that the linker never emitted.

Keep the [startup accessor](0411-give-the-startup-accessor-a-fixed-address.md)
at the same address across firmware updates. Different boards for the same
target can install the same package. A board that moves the accessor must
reinstall the program. Fixed links still use their original addresses.

## Trust and recovery

Apply [0048](0048-native-trust.md). Authenticate the publisher, target, file
size and digest. Hash each input chunk before changing it. Compare the result
with the signed file digest. Hash the output separately. Check the result
against flash readback. Never derive an expected digest from the store.

The package installer must save a protected claim before activation. Bind the
package, signed archive digest, manifest file number and native format to the
generation, digest suite and stored digest. Recover the package transaction
and check the installed origin before selecting a claim after restart. Retire
the matching generation with its stored digest before deleting its claim.
Keep the previous system image through a successful trial. Leases prevent reuse until each process ends.
A full store delays the update.
[0427](0427-start-installed-programs-from-store-records.md) replaces this claim and the trial rule.

The end of the stream can still reveal a bad digest or writable section.
Remember permanent refusals for the same authenticated file and firmware.
Retry temporary failures. The package installer must implement this policy.

## Impact on the design priorities

On 2026-12-25 the Arm and RISC-V C examples each had 16 relative relocations.
The Rust examples of 0401 each had one. Binding the accessor changes one
more word. A separate signed list would change 57 and 73 words for C and
26 and 27 for Rust. It would also add 120 to 308 bytes per file and require
a conversion before signing. The ELF table needs no extra package field.

The Arm SDK `hexdump` link had 117 relative relocations and a 1360-byte
prefix. It fits the table limit. The linker checks the prefix size before signing.
[0425](0425-keep-option-parser-state-in-each-native-process.md) then removed its only
writable data. The link now has 114 relocations and a 1344-byte prefix, and the
installation checks accept it.

Before the section header and digest error changes, the fixed writer
and stored open used 10330 bytes of Thumb flash. The
list used 12424 bytes in total. The ELF implementation used 13376 bytes,
including changes to shared checks. The extra 952 bytes avoid a second
signed description of the same relocations. Binding the accessor increased
the total by 10 bytes after normalization of a source path in a diagnostic.
Neither implementation added static RAM.

The ELF installation state takes 264 bytes. The C prefixes take 560 bytes
on Arm and 656 on RISC-V. With one 256-byte buffer the totals are 1080 and
1176 bytes. The list used 272 bytes of state and 648 to 836 bytes in total
for the four examples. These counts exclude stack frames and file operations.
The installer allocates no heap. Processor time and peak stack are unmeasured.

The comparison used Rust 1.100.0, `thumbv7em-none-eabihf`, `opt-level=z` and
one code generation unit. Relocatable links discarded unused sections and
used the same application interface declarations. The counts include code,
read-only data and initialized data. They exclude the board, process runtime
and link-time optimization. Use `mise run size:probe -- --native-stored-image`
to measure the integrated cost.

## Limits

Xtensa can use the segment of each referenced address to select the instruction
or data bias later. The installer does not support split buses. It also rejects
writable storage. A separate Arm experiment needs a private allocation for
each process and an explicit static base convention for r9 across entries,
workers and callbacks.
