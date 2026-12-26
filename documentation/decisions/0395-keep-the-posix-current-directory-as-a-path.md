# 0395. Keep the POSIX current directory as an unresolved path

- Status: Accepted
- Date: 2026-12-23
- Source: Recorded ([Issue 1119](https://github.com/xila-project/core/issues/1119))
- Crates: xila-abi-application
- Review trigger: A program needs a `getcwd` result without symbolic links, or walks above its root with relative paths. Also review when two or more programs in one firmware image call `chdir` or `opendir`.

## Context

The native POSIX layer keeps the current directory as a path string. The string
can contain a symbolic link and the parent components that follow it. A relative
lookup joins the string to the path, and Core resolves the result. This has
these effects:

- `getcwd` can return a path such as `/paths/link/..`.
- A relative path that goes above the process root fails with `EACCES`, unless
  the current directory is `/`. In POSIX, the parent of the root is the root.
- `opendir("link/..")` and `opendir` of the parent of the link can give the same
  `d_ino` to different entries.

Only Core knows which components are links. The application interface has no call
that reads a link or returns a resolved path, so the C code cannot correct the
string.

## Decision

Keep the path string. Do not add a call to the application interface. The SDK
README gives the limits.

## Impact on the design priorities

- RAM and flash memory: a prototype added one call that resolves a directory and
  returns its path without links. The call used the resolver of
  [decision 0218](0218-confine-native-directory-capabilities.md). It added 688
  bytes of flash memory (672 bytes of `.text` and 16 bytes of `.rodata`) and no
  static RAM. The measurement used `thumbv7em-none-eabihf`, the
  `release-embedded` profile and a probe that keeps the full system table
  (2026-12-23). Each firmware that has the native interface would pay this cost.
- The call can make `xila_path_absolute` unnecessary in a program that calls
  `chdir` or `opendir`. That function has 358 bytes of code on the same target.
  This is the largest possible gain for each program. The only programs in the
  Xila repositories that call these functions are the SDK example and test
  probe.
- CPU time: a relative lookup resolves the links of the current directory each
  time.
- Security and stability: a lookup above the root fails closed. The path string
  does not give access outside the capability.

## Alternatives that were rejected

- Return the resolved path from Core and store it in `chdir`: it corrects the
  three effects, but the flash cost has no known user.
- Add a lookup mode that keeps the parent of the root at the root: it corrects
  only the `EACCES` case, and it changes the resolver that confines each lookup.
- Fold the parent components in C: the result is incorrect after a symbolic
  link.

## Consequences

- Since [0432](0432-give-a-native-program-the-root-of-the-system.md), the
  `EACCES` case applies only to a confined program. The parent of the root
  directory of the system is the root directory.
- A ported program that walks up until `getcwd` returns `/` can fail when its
  current directory contains a link.
- If the target of a link in the current directory changes, relative lookups use
  the new target.
