# 0462. Refuse unknown program notes

- Status: Accepted
- Date: 2026-12-27
- Source: [Core #1572](https://github.com/xila-project/core/issues/1572)
- Crates: xila-native-loader
- Review trigger: the notes need more than one class of optional types.

## Context

An image tells the loader about itself in ELF notes with the name `XILA`. The loader ignored each type that it did not know. A later note can change how the host must start the program, for example with an entry that the host polls ([#1227](https://github.com/xila-project/core/issues/1227)). An older firmware then started the program in the old way, without an error. The Xila version stops such a program only if the version changes.

## Decision

The type number gives the rule:

- A type below `0x8000_0000` is required. A loader that does not know it refuses the image with `Error::UnknownAbiNote`, which gives the type.
- A type from `0x8000_0000` is optional. A loader that does not know it ignores the note.

Type 3, the export table of a shared library, is a known type. The loader does not refuse it in a program. `check_elf.py` applies the same rule when the SDK builds a program.

## Alternatives that were rejected

- Refuse each unknown type. A note that only gives information then needs a new firmware too.
- Require a new Xila version for each such note. The version then also refuses the programs that do not use the note.

## Impact on the design priorities

- RAM: none.
- Flash memory: one comparison and one variant of the error in the loader. It is not measured.
- Processor time: one comparison for each unknown note at the start.
- Security and stability: a program cannot start in a wrong way because the firmware is too old for one of its notes.

## Consequences

- The author of a new note must select its range. The number cannot change after a release.
- A firmware from before this decision ignores all unknown types.
- `stored.ld` wrote a `XILA` note of type 0 into a program that does not use the SDK. The loader refuses such an image: link it again. The script now writes this unused space as a note with an empty name.
