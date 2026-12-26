# Xila façade

`xila` is the public OS façade. The repository root is a virtual Cargo
workspace and selects this package by default; other crates can use the
workspace dependency `xila` or depend directly on smaller contracts. The façade,
main-workspace libraries and subsystems inherit their version from the root;
applications, drivers and standalone workspaces keep their own versions.

The services re-exported unconditionally are available with
`--no-default-features`. Audio, bootsplash, graphics, multicast DNS and TLS
remain opt-in. `multicast_dns` forwards to `network/multicast_dns` so a board
answers `<host name>.local` queries. `multicast_dns_lookup` forwards to
`network/multicast_dns_lookup` so a board finds other hosts by their `.local`
names. `multicast_dns_services` announces services.
`graphics` forwards to the executable's graphics support, and the
`graphics_rendering_rgb565` and `graphics_rendering_xrgb8888` features select
the corresponding pixel format. The `graphics_glyphs_*` features add the
alphabet of a language to the fonts for text outside the selected locale.
See [Glyph sets](../subsystems/graphics/README.md#glyph-sets). The
`graphics_keyboard_*` features add layouts and accented letters to the
[on-screen keyboard](../subsystems/graphics/README.md#on-screen-keyboard-layouts).
Enable `graphics_high_contrast` to add high contrast light and dark palettes
to the theme. See
[High contrast palette](../subsystems/graphics/README.md#high-contrast-palette).
It makes no claim of conformity to any accessibility standard.
Enable
`graphics_input_injection` to send synthetic pointer and keyboard events.
Enable `graphics_user_interface_inspection` to capture screenshots and read
the user interface tree. Semantic clicks require both features. The baseline
still includes networking through
`executable`; disabling graphics does not make the full façade a minimal MCU
runtime. Use the individual libraries for smaller configurations.

Enable `code_store` to reserve and lease immutable images. See the
[code store](../libraries/code_store/README.md) for the host experiment.
Enable `native_stored_image` to run native programs from these images.
Enable `native-stored-executables` to start installed programs from these images.
Enable `install_native_image` to relocate an immutable program into a free extent. See
[Running from the code store](../libraries/native_loader/README.md#running-from-the-code-store).

The minimum supported Rust version is 1.100. Development and CI use Rust
1.100.0. Host checks do not establish support on any particular MCU.

## Design decisions

- [0031. Keep the public xila facade in a dedicated crate](../documentation/decisions/0031-virtual-cargo-workspace.md)
- [0073. Resolve the default task test path at the call site](../documentation/decisions/0073-d4-task-test-path.md)
- [0076. Keep internal dependencies on individual Core crates](../documentation/decisions/0076-d7-facade-boundary.md)
- [0077. Keep facade imports explicit](../documentation/decisions/0077-d8-no-prelude.md)

Enable `terminal_interrupt` to select a foreground task and interrupt a
command from a terminal. See [task control](../subsystems/task/README.md#terminal-interrupts).
