# 0411. Give the startup accessor a fixed address

- Status: Accepted
- Source: [Core #1456](https://github.com/xila-project/core/issues/1456)
- Date: 2026-12-24
- Crate: xila-native-loader
- Review trigger: A stored program needs a second function of the firmware, or a board cannot reserve the address.

## Context

A stored SDK program holds the address of the firmware function that returns its startup block ([0401](0401-run-native-images-from-the-code-store.md)). Each firmware build can move `__xila_current_startup`. The loader then refuses the program. An update or a rollback of the firmware thus stops all stored SDK programs.

## Decision

- `native_loader::startup_accessor` jumps to `__xila_current_startup`. It is the only function in the section `xila_startup_accessor`. Stored programs hold its address, and `StoredImage::open` compares with it.
- The linker script of the board gives the section a fixed address. This address is part of the board layout, like the position of the code store. All firmware slots use the same address. If the slots run at different flash addresses, place the section in RAM at a fixed address. This costs its size in RAM.
- The function exists only with the `stored_image` feature. The RAM loader and the linked programs continue to use `__xila_current_startup` directly.
- The function is ordinary Rust code. No assembly is necessary, because only its start address must not change. The board script limits its size.

## Alternatives that were rejected

- Place `__xila_current_startup` itself in the section. This saves the jump, but the complete function then uses the reserved space. On a chip that needs the section in instruction RAM, this costs more RAM.
- Write a naked function for each architecture. The result has the same size with a tail call, and Xtensa assembly is not stable in Rust.
- Link or patch each stored program after an update. This writes flash at each update and needs one image for each firmware slot.
- Pass the address at launch. The program then needs a register or a word in RAM for it.

## Impact on the design priorities

A stand-in of the function, compiled with Rust 1.100.0 at `opt-level=z`, uses 12 bytes on `thumbv7em-none-eabihf`: a frame record of 8 bytes and a branch of 4 bytes. A linker adds a longer branch if the target is out of range. The board also loses the bytes between the vector table and the section, and the rest of the reserved space. Each call of the accessor by a stored program runs this jump. With the feature off, nothing is added.

Static RAM does not change when the section is in flash. On the Espressif chips, the code in flash starts after a gap with the size of the read-only data, so its address is not fixed. There, the section costs its size in instruction RAM. No Espressif board places it yet.

## Consequences

- A board that enables the code store must place the section before its first release. Without a placement, the programs run until a firmware build moves the function, and the loader then refuses them. The loader cannot detect a missing placement.
- A change of the address is a change of the board layout. All stored SDK programs then need a new link.
- The fixed address does not extend the compatibility of the interface. The version check of 0205 still applies to each program.
- The host test checks that the function is first and alone in its section. No board or emulator has run it.
