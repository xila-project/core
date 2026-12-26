# 0428. Give a loaded native program the home of its user by default

- Status: Superseded by [0432](0432-give-a-native-program-the-root-of-the-system.md)
- Date: 2026-12-25
- Source: [Core #689](https://github.com/xila-project/core/issues/689)
- Crates: xila-executable, xila-abi-application
- Review trigger: A program must run with less access than its user, or a native program gets a second directory capability.

## Context

A native program reads and writes files only through the directory in `XilaStartup.home`. A program linked into the firmware gets the home of its user by default. A loaded program got a home only if the caller used `Launch::with_home`. The service supervisor does this. The command line shell and `sudo` use `Launch::default()`. Thus, each installed native program that a user started had no directory, and each `fopen` failed with `EACCES`.

## Decision

`Launch::default()` gives a native program the home directory that the account of its user records, with read and write rights. The user is the one that `Launch::with_identity` selects, or the user of the caller. `Launch::with_home` replaces this directory.

This home is optional, because the caller did not ask for it. If the host cannot read the account or open the directory, it logs a warning and the program starts without a home, as before this decision. Examples are a service whose user has no home directory, and a user who cannot search a parent directory. An error of the home from `Launch::with_home` stops the launch.

A linked program keeps its stricter rule: only a directory that does not exist gives a warning, and each other error stops the launch.

A process that starts a child with `xila_process_spawn` still selects the home of the child. The default does not apply there.

## Impact on the design priorities

- RAM: no static RAM. Each launch reads the account and keeps one open directory. Not measured.
- Flash memory: the code that opens the home of a user was present with `native-executables`. The default is one constant. Not measured.
- Processor time: one account lookup and one directory open for each launch.
- Security and stability: a loaded program can read and write the files of its user. Native code is trusted ([0048](0048-native-trust.md)), and the file permissions still apply.
- Maintainability: linked and loaded programs have the same default directory. The rule for its errors is different.

## Alternatives that were rejected

- Call `Launch::with_home` in the shell, in `sudo` and in each launcher. Each new launcher can omit the call, and the program then fails without a clear cause.
- Give the program the root directory `/`. The paths of the shell and the program would agree, but the present confinement ([0218](0218-confine-native-directory-capabilities.md)) would no longer limit a mistake of the program to one home.

- Stop the launch if the default home gives an error, as for a linked program. A service that starts without `Launch::with_home` then fails, although it needs no home.

## Consequences

- An absolute path in the program starts at the home of the user, not at the root directory of the system. A path that the shell completes, such as `/users/alice/notes.txt`, does not open in the program.
- A relative path also starts at the home, not at the current directory of the shell. A program can thus open the file with the same name in the home, without an error. [Core #1528](https://github.com/xila-project/core/issues/1528) must correct this before 0.1.
- WebAssembly programs do not use this option and do not change.

## References

- [0213](0213-run-firmware-linked-native-programs.md), the default for linked programs
- [0395](0395-keep-the-posix-current-directory-as-a-path.md), the current directory of a program
