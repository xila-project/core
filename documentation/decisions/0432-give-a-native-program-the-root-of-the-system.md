# 0432. Give a native program the root directory of the system

- Status: Accepted
- Date: 2026-12-26
- Source: [Core #1528](https://github.com/xila-project/core/issues/1528)
- Crates: xila-abi-application, xila-executable, xila-virtual-file-system
- Review trigger: Native programs from other publishers must run with less access than their user.

## Context

By [0428](0428-give-a-native-program-the-home-of-its-user.md), the paths of a native program started at the home of its user. The path `/users/alice/notes.txt` of the shell was `/notes.txt` in the program, and a relative path did not start at the current directory of the shell. Shell completion, scripts and ported programs gave the wrong file or an error. A program could not open `/temporary`, a device or a storage card.

The shell writes its current directory in the variable `Current_directory` before each command. A new task copies the environment of its parent.

## Decision

- `XilaStartup.root` and `XilaSpawn.root` replace the `home` fields. The program has one directory capability, where all its paths start.
- By default, `root` is the root directory of the system, with read and write rights, for loaded and linked programs. It is `DirectoryCapability::namespace`, which needs no open directory. It crosses mounts, follows absolute symbolic links and keeps `..` at the root.
- The host sets `HOME` from the account if the environment does not have it. It sets `Current_directory` to `HOME` if the environment does not have it. An error here does not stop the launch.
- `Launch::with_root` and `LinkedRoot::Path` confine a program. `root` is then the open directory, with the rules of [0218](0218-confine-native-directory-capabilities.md), and the host sets `HOME` and `Current_directory` to `/`. If the host cannot open the directory, the program does not start. The service supervisor uses `Launch::with_root` for each packaged service.
- A native child gets a copy of a directory of its parent or no files. No call gives the root directory of the system to a confined program.
- A child of a different format, such as a WebAssembly module or a built-in program, does not use `XilaSpawn.root`. The permissions of the user are its only limit, also if its parent is confined or has `LinkedRoot::SystemReadOnly`.
- The software development kit takes the first current directory from `Current_directory`. `chdir` updates the variable, and `posix_spawn` adds it to an explicit environment.

## Security cost

A defective or malicious native program can now read and change each file that its user can, not only the files in the home of its user.

Native code is trusted ([0048](0048-native-trust.md)), and it can write each byte of the firmware on a board without memory protection. The confinement was thus a protection against mistakes, not against an attack. A launcher that wants this protection confines the program:

```rust
let root = RootDirectory { path, rights: RootDirectory::READ_WRITE };
execute_with(context, program, arguments, standard, None, Launch::default().with_root(root))
```

## Impact on the design priorities

- RAM: the size of the startup block and of the host state does not change. Each program has one open directory less, which used 196 bytes and two path buffers on LittleFS (0218). It has one allocation for the capability, and the variables `HOME` and `Current_directory` if the parent did not have them. A program that uses a relative path keeps the text of its current directory in its heap.
- Flash memory of the host with `native_executables`, together with the new type of capability: 160 bytes less than the commit `424195a0`, and 128 bytes more on an older base (`thumbv7em-none-eabihf`, `release-embedded`, 2026-12-26). Firmware without native programs does not grow, because the Cargo feature `namespace_capability` contains the new type.
- Flash memory of a program: the path code grows by 204 bytes, and `posix_spawn` by 91 bytes (`thumbv7em-none-eabihf`, `-Os`, objects before the link, 2026-12-26).
- Processor time: a launch does not open a directory. Each lookup from the root directory of the system makes one path string.
- Security and stability: see the security cost.
- Maintainability: loaded and linked programs have the same rule, and no default can stop a launch.

## Alternatives that were rejected

- Keep the home as the root, and let the shell translate paths. The shell cannot know which arguments are paths, and files outside the home stay out of reach.
- Give two capabilities, the home and the root directory. Each program keeps one more open directory, and the two sets of paths do not agree.
- Open the root directory `/` as in 0218. Such a directory refuses absolute symbolic links and, with some file systems, each mount.
- Put the current directory in the startup block or in the task. The shell already gives it to each command through the environment.

## Consequences

- Programs that opened files through `home` must use `HOME` for the files of the user.
- A program that starts without a shell, for example from the graphical interface, starts in the home of its user, because only the command line shell and `sudo` set `Current_directory`. A relative path thus still opens a file of the home. The command line shell keeps its own first directory, `/`.
- The host does not check that the home exists. If it does not, a relative path of such a program gives `ENOENT`.
- `LinkedHome::User` has no replacement. A linked program that keeps a file of its user must read `HOME`.
- Records 0428 and 0395 change: 0428 is superseded, and the `EACCES` case of [0395](0395-keep-the-posix-current-directory-as-a-path.md) applies only to a confined program.
- A descriptor from `open` on a directory stays confined. `openat` cannot leave it, also in a program that has the root directory of the system.
