<h1>
<picture>
  <source media="(prefers-color-scheme: dark)" srcset=".github/brand/header-dark.svg">
  <img src=".github/brand/header-light.svg" alt="Xila Core — Kernel subsystems and reusable libraries." width="1280">
</picture>
</h1>

[Documentation](https://www.xila.dev/docs/) ·
[Try Xila](https://platforms.xila.dev/) ·
[Community](https://matrix.to/#/#xila:anneraud.fr)

Build embedded experiences with **Xila**, a modular, open-source operating system
written in Rust. Xila brings together WebAssembly (Wasm) applications, an LVGL
graphical interface, task management, networking, and storage for
resource-constrained devices.

[![codecov](https://codecov.io/github/Xila-Project/Core/graph/badge.svg?token=01M6GQFBEC)](https://codecov.io/github/Xila-Project/Core) [![vulnerabilities](https://vulnerabilities.xila.dev/badges/b619696bc915703800b1166ef3496abc.svg)](https://vulnerabilities.xila.dev/public/77c21accb207ba9e806b97b994d63a3f)
[![Translation status](https://translate.anneraud.fr/widget/xila-core/svg-badge.svg)](https://translate.anneraud.fr/engage/xila-core/)
[![License: Apache 2.0](https://img.shields.io/badge/License-Apache%202.0-blue.svg)](https://www.apache.org/licenses/LICENSE-2.0)

## What you can explore

- **Wasm applications:** run guest programs with the Wasmi runtime and explore
  the included Calculator and Weather apps.
- **Graphical interfaces:** build on LVGL, the shared Shadcn theme, and Xila's
  graphical shell.
- **OS building blocks:** work with task scheduling, a virtual filesystem,
  device drivers, and networking through portable Rust crates.
- **Native development:** develop and investigate CPU and memory use on Linux
  before validating shared code on your intended embedded target.

Xila is under active development. Hardware support varies by target; native and
browser examples provide development environments, not proof that a particular
board is supported. See the [capabilities and limits](https://www.xila.dev/reference/)
before choosing a target.

## Start here

New to Xila? Follow the [native tutorial](https://www.xila.dev/tutorials/native)
for a guided first run, or the [browser tutorial](https://www.xila.dev/tutorials/browser)
to build a Wasm guest and run Calculator in browser-hosted Xila. To create an
application, start with [building a guest](https://www.xila.dev/how-to/build-guest).

This repository contains the OS implementation. The
[website repository](https://github.com/xila-project/website) contains the
documentation and learning guides.

## Build and check Core

Install [mise](https://mise.jdx.dev/getting-started.html). By default, this
repository selects the `development` tasks. Tools are installed on demand per
task; optionally preinstall all development task tools in one pass:

```bash
mise trust
mise install --include-task-tools # optional: preinstall development task tools
mise bootstrap packages apply --manager apt
mise run deps:npm
mise run check:all               # Linux host + WASM guest checks
```

No development container is required. `.miserc.toml` selects
`mise.development.toml` by default; tasks select host or WASM targets, formatting
or coverage tools as needed, including developer-only `format:*`,
`translate:*` and `dev:*` tasks. `mise.toml` holds reusable namespaced tasks
such as `check:host` and `docs:all`.
CI selects `mise.ci.toml`, where tools are declared on individual
tasks so a job installs only the tools its tasks use. On Debian/Ubuntu, native
packages are provisioned from the selected environment with
`mise bootstrap packages apply --manager apt` (mise requests sudo when needed).
Developer Cargo build tasks are wrapped by mbx through Mise's native Rust
integration. Tools are not activated globally: use `mise run build:cargo -- ...`
or `mise run run:cargo -- ...` for ad-hoc Cargo commands with this setup.
CI uses the mbx GitHub Action and its wrapper instead, avoiding a second mbx
installation in CI. Formatting tasks select only rustfmt, Taplo or Node, with
no build targets, Clippy, mbx, coverage tools or native-package bootstrap.

Other checks:

```bash
mise run clippy:all
mise run format:rust -- --check
mise run format:toml -- --check
MISE_ENV=ci mise run ci:quality-js
```

Run `mise run size:probe` to check the Cortex-M flash and static RAM budgets.
If a deliberate change requires a new baseline, run
`mise run size:update-baseline` and add a `Size baseline update: <reason>`
line to the pull request body. See the [Core size probe](tools/size_probe/README.md) for requirements
and coverage.

Native and browser assemblies, drivers, seed images, audio playback examples and
hardware-specific setup now live in [Platforms](https://github.com/xila-project/platforms).
Official guest and native applications live in [Applications](https://github.com/xila-project/applications).

Some Core integration tests build official guests. Check out Applications at the
revision listed in this workspace's `Cargo.toml`, and set:

```sh
export XILA_APPLICATIONS_MANIFEST=/absolute/path/to/applications/Cargo.toml
export XILA_APPLICATIONS_ROOT=/absolute/path/to/applications
export XILA_FONT_CATALOG_ROOTS=/absolute/path/to/applications
```

The manifest selects the external workspace for integration tests; the other
variables supply guest catalogs to localization checks and CJK font generation.
Cargo's Core source patch in the root manifest keeps development dependencies on
Platforms and Applications on the same local Core crate identities.

Tool versions are centralized in `[vars]` in `mise.toml`; npm dependencies are pinned by
`package-lock.json`. Local task names are listed by `mise tasks` and run with
`mise run <task>`. Tool pins do not freeze untracked Cargo lockfiles or moving
Git dependencies.

ESP-IDF, flashing and serial permissions need separate setup: follow the esp-rs
[Xtensa](https://docs.esp-rs.org/book/installation/riscv-and-xtensa.html) or
[RISC-V](https://docs.esp-rs.org/book/installation/riscv.html) guides. Host/WASM
checks do not prove ESP32, nRF, STM32 or other hardware correctness.

Targets with atomic load/store but no compare-and-swap (ESP32-C2, ESP32-C3 and
ESP32-S2) are supported via [`portable-atomic`](https://docs.rs/portable-atomic)
for device atomics and [`portable-atomic-util`](https://docs.rs/portable-atomic-util)
for `Arc`/`Weak`. Core's crates never select a `portable-atomic` backend: the
firmware enables `portable-atomic`'s `unsafe-assume-single-core` or
`critical-section` feature (esp-hal already enables `unsafe-assume-single-core`
for these chips), or builds with `--cfg portable_atomic_unsafe_assume_single_core`.
Without one, the build stops with `"dependents require atomic CAS but not
available on this target by default"`. `MISE_ENV=ci mise run ci:bare-metal-no-cas`
checks `riscv32imc-unknown-none-elf` with the single-core backend.

### Host coverage

Pull requests, pushes to `main`, and scheduled extended checks upload host
coverage to Codecov. The report shows which compiled lines the host tests
exercise.

For a function or other item that requires an embedded target, put a target
condition on the item, for example `#[cfg(target_os = "none")]` for bare metal.
Add a comment above the condition that names the target requirement. Compiling
the item only for its target keeps it out of the host report. Keep shared code
in the report and keep exclusions at item scope.

## Localization

Xila embeds each language at compile time and tracks per-crate translations with
[Tolgee](https://translate.anneraud.fr/engage/xila-core/). English (`en`)
is the fallback, with French (`fr`), Spanish (`es`), German (`de`), Brazilian Portuguese (`pt-BR`), Italian (`it`) and Polish (`pl`) catalogs. Build
the host, Wasm applications, fonts and seed image with the **same**
`EMBEDDED_I18N_LOCALE` value.

Simplified Chinese (`zh-CN`) catalogs are available for validation, with
catalog-subsetted Source Han Sans SC glyphs alongside Montserrat. Native-speaker
and embedded-target review are still pending; Chinese is not yet enabled for
deployment. See the [Chinese font and validation notes](subsystems/graphics/fonts/README.md).

See [localized build and contribution instructions](tools/localization/README.md) for
validation commands, translation review and artifact compatibility.

## Graphics theme

Graphics uses [lvgl_theme_shadcn](https://github.com/AlixANNERAUD/lvgl_theme_shadcn)
with the Zinc dark palette and Xila's generated fonts. The theme compiles alongside
LVGL using the same configuration and custom allocator. `Manager::update_theme`
updates the shared palette, including existing widgets, under the LVGL lock.

Prefer `graphics::theme::set_surface` and LVGL's Shadcn variant/error helpers over
local theme colors. Keep layout, transparent overlays, application branding and
specialized typography local where needed. Theme helpers require the graphics
lock, just like other LVGL calls.

## Native profiling

Profiling tools, runtime instrumentation tests and the full measurement guide
are maintained in [Platforms](https://github.com/xila-project/platforms/tree/main/tools/profiling).

## Find your way around

| Directory                      | Contents                                                                     |
| ------------------------------ | ---------------------------------------------------------------------------- |
| [`core/`](core/)               | Public `xila` façade and re-exports.                                         |
| [`devices/`](devices/)         | VFS device class contracts (`File::control` commands and ABI payloads).      |
| [`subsystems/`](subsystems/)   | Runtime-owned services: tasks, VFS, networking, graphics, memory, and time.   |
| [`libraries/`](libraries/)     | Reusable contracts, algorithms, adapters, and concrete implementations.      |
| [`drivers/`](drivers/)         | Generic portable VFS device implementations and adapters.                    |
| [Applications](https://github.com/xila-project/applications) | Wasm host runtime, guest API, and ABI tests. |
| [`tools/`](tools/)             | Core verification and localization tools.                                    |

The root Cargo manifest is a virtual workspace. A plain `cargo check` selects the
`xila` façade; use `cargo check --workspace` to check all members.

The [component map](https://www.xila.dev/explanation/architecture/components)
connects the source tree to architecture explanations and API references.

## Contribute

Start with the [contributor guide](https://www.xila.dev/how-to/contribute-core)
and [AGENTS.md](AGENTS.md) for development conventions. Browse
[open issues](https://github.com/xila-project/core/issues) for planned work,
report bugs with reproduction steps, or help improve
[translations](https://translate.anneraud.fr/engage/xila-core/).

Join the [Xila Matrix room](https://matrix.to/#/#xila:anneraud.fr) to discuss
ideas or ask for help.

## License

This project is under the [Apache License 2.0](license.md).

<!-- xila:footer:start -->

---

Part of **[Xila](https://www.xila.dev/)** ·
[Repositories](https://github.com/xila-project) ·
[Community](https://matrix.to/#/#xila:anneraud.fr)

Special thanks to [Martin Legand](https://www.behance.net/martinlegand) for generously designing the Xila logo.

<!-- xila:footer:end -->
