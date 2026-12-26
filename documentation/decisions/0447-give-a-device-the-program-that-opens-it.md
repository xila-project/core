# 0447. Give a device the program that opens it

- Status: Proposed
- Date: 2026-12-26
- Source: Recorded ([Core #1292](https://github.com/xila-project/core/issues/1292))
- Crates: `xila-file-system`, `xila-virtual-file-system`, `xila-task`, `xila-users`
- Related: [0025. Bind descriptor metadata changes to the opening task](0025-descriptor-authority.md), [0410. Run each packaged service as its own user](0410-run-each-packaged-service-as-its-own-user.md)
- Review trigger: A device needs the program for each read or write, or a device needs more of the program than its user and name.

## Context

A device in user space can need to know which program uses it. The first example is the queue of notifications: it limits the messages of each program and shows the source to the user.

A program must not choose this name itself, because it could then use the name of another program. Only the kernel knows the task that opens a node. A device did not get this information: `BaseOperations::open` has only the context of the opening.

## Decision

Core gives the identity of the opener to a device, and nothing more. The queue of notifications, its message format and its limits are policy. They belong to Applications, beside the program that shows the messages.

**Function.** `CharacterDevice::open_for` gets the user of the task and a function that returns the name of the program. With the Cargo feature `device_opener`, the virtual file system calls it instead of `open`. The default calls `open`, so no other device changes. The feature is off by default.

**Name.** The kernel selects the name in this order:

1. For a service, it is `package/` and the package identifier, from the name of its user (record 0410).
2. For a package that a runtime verified, it is `package/` and the identifier. The task of each WebAssembly guest has the name of the runtime, so the runtime replaces it with `task::Manager::set_name` after the verification.
3. For each other program, it is the name of its file. The user can choose this name, for example with a link.

A file name has no `/`, so it cannot start with `package/`. A device can thus separate a verified package from another program. The constants are `file_system::PACKAGE_NAME_PREFIX` and `users::names::SERVICE_NAME_PREFIX`.

**Time.** The device gets the identity one time, at the opening. A program that inherits the descriptor has the identity of the program that opened it, as for the authority of record 0025.

## Impact on the design priorities

- RAM: none. The name is allocated only when a device asks for it, and the device decides what it keeps.
- Flash memory: not measured. With the feature on, the function table of each character device has one more pointer. With the feature off, the linker removes `set_name` when nothing calls it.
- CPU time: one more indirect call for each opening of a character device.
- Security and stability: the name comes from the kernel and not from the data of the program.
- Maintainability: one method of a trait, one method of the task manager and one private function.

## Alternatives that were rejected

- The queue of notifications in Core. A first version had it in `xila-drivers-core`. It needs no other function of the kernel, and only the graphical shell reads it.
- The task in `BaseOperations::open`. Each device would then change, and a device could read the name only through the task manager.
- The name from the task that polls the write. A WebAssembly guest writes with a synchronous probe, which has no task.
- The name of the program in the message. A program could then use the name of another program.
- A period in the name as the mark of a package. A link can have the name of a package identifier.

## Consequences

- A program that is not in a package can have the file name of another program. A device that shows the name must also show that it is not verified.
- Native code has no memory protection (record [0048](0048-native-trust.md)), so the identity is reliable for WebAssembly guests and for programs with errors, not against hostile native code.
- A block device does not get the identity. No case needs it.
