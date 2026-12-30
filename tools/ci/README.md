# CI workflows

`ci.yml` runs the primary checks. The branch rule "Protect main" requires each
job by its status check name.

| Workflow | Job | Pull request | Merge queue | After the merge |
| --- | --- | --- | --- | --- |
| `ci.yml` | `Quality`, `Host`, `Bare metal` | Yes | Yes | No |
| `ci.yml` | `Concurrency models`, `Verification`, `Xtensa`, `WASM`, `ABI`, `Localization`, `SDK`, `Build Core documentation` | No, reported as skipped | Yes | No |
| `coverage.yml` | `Host coverage` | Yes, not required | No | Yes, baseline of Codecov |
| `fuzz.yml` | `Fuzz every target` | When the paths match, not required | No | Each night |
| `pages.yml` | Documentation site | No | No | Yes |
| `main-validation.yml` | `Start CI on main` | No | No | Yes, starts `ci.yml` only when the queue did not test the commit |

A job that only the queue runs has the condition
`if: github.event_name != 'pull_request'`. GitHub counts a skipped job as
passed, so a required job has no other condition, no `needs:` and no matrix. On a
pull request, `Quality` fails when the branch rule has no merge queue. When
you add, rename or remove a job, change the required checks of the rule and the
lists in `test_workflows.py`. To run every job on a branch before the queue, use
`gh workflow run ci.yml --ref <branch>`. Do this for a change of the software
development kit, the Wasm guests, the ABI, the translations or the Xtensa code.
The queue checks all locales.

A push to `main` does not run `ci.yml` when the queue tested the commit. After a
merge that bypasses the queue, `main-validation.yml` starts the full run.
[Decision 0426](../../documentation/decisions/0426-validate-pull-requests-in-a-merge-queue.md)
has the measurements and the reasons.

The `sdk-*` jobs (one for each SDK target, with the same steps) build the native SDK archive with `mise run ci:sdk-build`,
check the example image's ELF contract with `ci:sdk-verify` and upload
`xila-sdk-<xila_version>-<target>.tar.zst` as a workflow artifact; publishing it as a release asset is
not automated yet. Its packages (`lld`, `llvm`, `cmake`, `zstd`, and the Arm GNU toolchain
for Cortex-M) come from mise bootstrap packages in the `sdk` and `sdk-arm` environments.
`ci:host-tests` also builds the host SDK, because `test:native-loader` compiles the example
with it and runs it through the loader.

`extended.yml` runs coverage, ABI coverage/Miri, and profiling checks nightly or
manually. Version-tag image publication calls this workflow on the tag commit and
requires its exact SHA to pass. Main image publication waits for successful
primary CI and image smoke tests, but not extended validation.

`ci:crates-miri` runs the tests of the crates that contain `unsafe` code with Miri. Its
package list is in `mise.ci.toml`. The `memory_32` job runs the list on
`i686-unknown-linux-gnu` and the `memory_64` job runs it on the 64-bit host. Miri cannot
call C code or switch stacks: a test that needs this has
`#[cfg_attr(miri, ignore = "<reason>")]`. Add a crate to the list when all its other tests
pass. Miri does not run in pull requests.

Each workflow that builds Applications sources has one `APPLICATIONS_REVISION` value.
`ci.yml` and `coverage.yml` pin the same commit, so that a change in Applications does not
block a pull request of Core. The nightly run of `extended.yml` uses `main`, so it shows
after one day that the two repositories differ. When it fails for this reason, correct the
cause or move the pin in `ci.yml` and `coverage.yml` to a commit that passed the continuous
integration of Applications. A workflow that calls `extended.yml` for a release must give
the Applications commit of the release in the input `applications_ref`.

`runtime.yml` never publishes PR images. `pages.yml` rebuilds documentation,
deterministic filesystem images, and all locale demos after each push to `main`.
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

WASM and ABI use the action's `target` payload, including Cargo downloads.
Host (which tests independent workspaces), coverage, documentation, Xtensa and
Pages use `objects` to cover multiple workspaces and custom target directories.
Objects payloads do not carry Cargo registry downloads.

GitHub keeps 10 GB of cache for a repository and removes the entries that no run
used for the longest time. The shared action keys an `objects` entry on the lock
files, so a job saves it once for each change of them. Bare metal and
localization have no compile cache: their entries of 1.5 GB and 1.9 GB do not fit
beside those of host and coverage. Each job family and ABI memory mode has a separate cache generation
(isolating both primary keys and fallback restore prefixes), and
the action keys name the selected Rust toolchain.

PRs (including forks), the merge queue, tags and schedules are restore-only. A
queue branch has its own cache scope, which no other run can read. Successful
default-branch pushes can save: this applies to coverage and Pages. The jobs of
`ci.yml` save only in a manual run on `main`. `main-validation.yml` starts that run
each night, so a new set of lock files has its cache after one day at most. After a change of a toolchain or
of many dependencies, start it by hand: `gh workflow run ci.yml --ref main`. To
refresh the extended-validation caches, dispatch that workflow on `main`. Runtime image builds retain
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
  package step also has a 15-minute step timeout, 10 minutes for the Arm emulator.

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
