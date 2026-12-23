# CI workflows

`ci.yml` runs the primary quality, host, WASM, ABI, and localization checks.
The jobs run independently. The branch rule "Protect main" requires each job by
its status check name, except `Host coverage`. When you add, rename or remove a
job, change the required checks of the rule and `REQUIRED_CHECKS` in
`test_workflows.py`. A required job has no `if:` and no `needs:`, because GitHub
counts a skipped job as passed. On PRs, localization checks select affected
catalogs and always expand to all locales for shared localization/build
infrastructure. Main runs all seven locales.

The `sdk` job (one run per SDK target) builds the native SDK archive with `mise run ci:sdk-build`,
checks the example image's ELF contract with `ci:sdk-verify` and uploads
`xila-sdk-<xila_version>-<target>.tar.zst` as a workflow artifact; publishing it as a release asset is
not automated yet. Its packages (`lld`, `llvm`, `cmake`, `zstd`, and the Arm GNU toolchain
for Cortex-M) come from mise bootstrap packages in the `sdk` and `sdk-arm` environments.
`ci:host-tests` also builds the host SDK, because `test:native-loader` compiles the example
with it and runs it through the loader.

`extended.yml` runs coverage, ABI coverage/Miri, and profiling checks nightly or
manually. Version-tag image publication calls this workflow on the tag commit and
requires its exact SHA to pass. Main image publication waits for successful
primary CI and image smoke tests, but not extended validation.

`runtime.yml` never publishes PR images. `pages.yml` rebuilds documentation,
deterministic filesystem images, and all locale demos after successful main CI.
The benchmark and cache-benchmark workflows have been removed.

## Caching

Validation and Pages build jobs use the pinned shared `xila-project/workspace/.github/actions/setup-rust` composite action, which calls `jdx/mr-boxington-action@v1`. It reuses mbx
from `PATH`, installing it only on runners where it is absent; there is no
second project-managed mbx installation. The mise Cargo wrapper enables mbx
when `XILA_MBX=1`, including nested mise tasks and explicit nightly selections.
Quality checks do not opt in. No workflow retains sccache or `Swatinem/rust-cache`.

The Xtensa tasks call the `esp` toolchain through `rustup`, so `ci:xtensa` runs
`mbx` for it when `XILA_MBX=1`. The Xtensa job also caches the toolchain that
`ci:toolchain-xtensa` installs, keyed on the Rust, Xtensa GCC and espup pins.

WASM and profiling use the action's `target` payload, including Cargo downloads.
Host (which tests independent workspaces), ABI, coverage, localization, Xtensa
and Pages use `objects` to cover multiple workspaces and custom target directories.
Objects payloads do not carry Cargo registry downloads. Locale-specific target
directories remain separate, while content-addressed objects share one job
bundle. Each job family and ABI memory mode has a separate cache generation
(isolating both primary keys and fallback restore prefixes), and
the action keys name the selected Rust toolchain.

PRs (including forks), tags, schedules, and Pages `workflow_run` builds are
restore-only; successful default-branch pushes can save. To seed or refresh
the extended-validation and Pages caches, manually dispatch those workflows
on `main`: only main-branch dispatches are permitted to save. Their scheduled
and `workflow_run` executions then reuse those entries; the action does not
support automatic saving for these event types. Runtime image builds retain
BuildKit/GitHub Actions caching.
No cache timing or benchmark workflow is added by this migration.

## Local checks

Host, WASM, profiling, and deep ABI jobs call named leaf tasks in separate
GitHub Actions steps, exposing individual timings and failures. Their local
wrappers (`ci:host`, `ci:wasm`, `ci:profiling`, `ci:abi-deep`) run exactly the
same tasks sequentially and stop at the first failure. Each leaf declares its
own tools and native package dependencies and can also be run independently,
for example `MISE_ENV=ci mise run ci:host-font-tests`. Job-level mbx settings
apply to every leaf and nested task, just as they do to the local wrappers.

`mise.toml` contains reusable tasks. CI orchestration (`ci:*`) and
Pages builds are defined completely in `mise.ci.toml`,
alongside their tools and package dependencies; select them with `MISE_ENV=ci`.

Version pins live once in `[vars]` in `mise.toml`; variables do not activate
tools. Reusable `[task_templates]` tool clusters are selected with `extends`,
independently of native bootstrap dependencies. Both CI and development keep
tools task-local: Rust formatting requests only Rust/rustfmt (no targets), TOML
formatting only Taplo, and JSON formatting only Node. No formatter bootstraps
native packages. `mise install --include-task-tools` is an optional full local
preinstall, not a prerequisite for running a single task.
The compiler-preparation tasks also export the central stable/nightly pin to
the mbx action's `toolchain` input, so workflow cache keys track the same pin.

Bootstrap clusters cover linker-only, native GUI, and benchmark packages.
The regular host lint includes the audio library and headless driver, and the
workspace tests exercise headless audio without a hardware backend. Native-audio
feature lint/tests are not part of regular CI; the adapter remains available for
the native example. Native GUI builds still need the host package cluster.
Templates do not
implicitly attach bootstrap steps. Do not override a template's `tools.rust` assuming its
components or targets will merge: a task replaces that entire tool entry.
See [Mise task templates](https://mise.jdx.dev/tasks/templates.html) and
[bootstrap packages](https://mise.jdx.dev/bootstrap/packages/).

All task names use `<namespace>:<command>`. Developer-only formatting,
translation, interactive Cargo, coverage and pre-commit tasks live in
`mise.development.toml` (for example `format:rust` and `dev:before-commit`).
CI has its own check-only `ci:format-rust` and `ci:format-toml` tasks and does
not load the development toolset. Shared commands include `check:host`,
`clippy:guest`, `docs:all`, `image:native`, and `deps:npm`. Old names are not aliases.

CI native package declarations live in `mise.ci.toml`, not workflow APT commands.
CI build tasks depend on `ci:packages-linker` (Clang/Mold) or `ci:packages-host`
(also GUI libraries), and the host tests on `ci:packages-host-sdk`. Every
`ci:packages-*` task runs `tools/ci/install_packages.py` with its environment
filter, so the package rules live in one place:

- When mise reports every package of the set as installed, it does nothing. Each
  build job therefore installs its packages once, in a `Setup | Native packages`
  step (`Setup | SDK build packages` in the SDK job), and the build tasks'
  dependencies then cost nothing. A developer who runs a build task directly still
  gets the packages through that dependency.
- On a developer machine it runs the same
  `mise bootstrap packages apply --manager apt --update --yes` as before, and
  changes no apt configuration.
- On a GitHub Actions runner, apt mirrors sometimes serve archives at a trickle
  (core#792: 95 MB at 67 kB/s, 24 minutes). The helper downloads first, under
  limits: `apt-get update` once per job (60 seconds), then
  `apt-get install --download-only` (180 seconds), both with apt retries and
  30-second read timeouts. A failed or slow attempt is retried up to three times
  in all, with the next mirror of `/etc/apt/apt-mirrors.txt` first, and apt resumes
  the archives it started. mise then installs from the local archive cache. Each
  package step also has a 15-minute step timeout.

Formatting and quality tasks have no package-setup dependency. Run the helper
with `--dry-run` (and `GITHUB_ACTIONS=true` to see the runner path) to print its
commands without changing the system.
Benchmarks run package setup, including GNU time, before their timed commands.

```sh
MISE_ENV=ci mise run ci:policy-tests
actionlint .github/workflows/*.yml
MISE_ENV=ci mise run ci:host
MISE_ENV=ci mise run ci:wasm
MISE_ENV=ci CI_ABI_MEMORY=memory_32 mise run ci:abi
MISE_ENV=ci CI_LOCALES="en fr es de pt-BR it pl" mise run ci:localization
MISE_ENV=ci mise run ci:coverage
MISE_ENV=ci mise run pages:build
```

The extended Miri and Pages demo tasks declare their pinned nightly toolchain,
components and targets in `tools.rust`; mise installs them on demand, without a
separate nightly setup task. Runtime image smoke tests require Docker.
