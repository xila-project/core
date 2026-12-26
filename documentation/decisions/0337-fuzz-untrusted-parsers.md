# 0337. Fuzz the parsers that read untrusted data in a separate workspace

- Status: Accepted
- Date: 2026-11-30
- Source: Recorded ([Core #904](https://github.com/xila-project/core/issues/904))
- Crates: `fuzz/` and the crates that it tests
- Review trigger: A new parser reads data from the network, a storage device, a debug client or a Wasm guest.

## Context

Core parses data that it does not control: server responses, storage images, debug frames, crash records, configuration files, ELF images and Wasm guest arguments. A panic, an unbounded loop or an unbounded allocation in such a parser stops the device. Unit tests check only the inputs that their authors thought of. Package Manager already fuzzes its parsers with cargo-fuzz and libFuzzer (`xila-project/package_manager#91`).

## Decision

Fuzz each such parser with cargo-fuzz, libFuzzer and AddressSanitizer, as Package Manager does. Put the harnesses in `fuzz/`, a Cargo workspace of its own that depends on the Core crates by path. Only the fuzz job uses the pinned nightly compiler. A crate exposes a private parser to the harnesses only through a `fuzzing` Cargo feature, which firmware builds never enable. On a pull request, one CI job builds every target and runs each one for 5 seconds. Each night, run every target for 600 seconds, in five jobs that each take every fifth target.

## Impact on the design priorities

- RAM: no cost. Firmware builds do not change.
- Flash memory: no cost. The `fuzzing` features are off in every firmware build.
- CPU time: no cost on the device. A pull request takes one CI job. The night run takes at most five jobs at the same time.
- Security and stability: coverage-guided exploration with a memory error detector, on every pull request that touches Core code. The long runs find the deeper bugs after the merge.
- Maintainability: one more workspace with its own lockfile and seed corpus.

## Alternatives that were rejected

Property tests in the unit test suites on stable Rust: rejected because they have no coverage guidance and no AddressSanitizer build, so they miss deep states and memory errors in C code such as LittleFS and LVGL. Fuzzing through integration tests on a running system: rejected because each execution is slow and rare states stay out of reach.

## Consequences

A bug that a target needs more than 5 seconds to find appears in the next night run, not in the pull request that adds it.

The first choice, until 2026-12-23, was one job per target, with 120 seconds on pull requests and 1800 seconds each week. A pull request then started 19 of the 20 concurrent jobs of the organization and used about 80 runner minutes (measured on 2026-12-23). The second choice, until 2026-12-26, was one job with 15 seconds for each target. The fuzz step took 6 of the 9.4 minutes of the job. In the six failed runs with a fault in the tested code, the fault appeared less than 0.5 seconds after the start of the target, so 5 seconds keep a margin. Review these durations when the organization has more concurrent jobs, or when the night runs find bugs that a longer pull request run would find.

The harnesses build only on the pinned nightly compiler, so a nightly change can break the fuzz job without breaking the firmware. A harness that needs a private function adds it to the `fuzzing` module of the crate. The seed corpus in `fuzz/seeds/` comes from the unit-test inputs and `mise run fuzz:seeds`, except four hand-written `vfs_path` seeds.

## References

- [Core #904](https://github.com/xila-project/core/issues/904)
- [Package Manager #91](https://github.com/xila-project/package_manager/issues/91)
- [`fuzz/README.md`](../../fuzz/README.md)
