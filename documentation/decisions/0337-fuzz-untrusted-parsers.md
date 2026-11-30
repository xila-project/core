# 0337. Fuzz the parsers that read untrusted data in a separate workspace

- Status: Accepted
- Date: 2026-11-30
- Source: Recorded ([Core #904](https://github.com/xila-project/core/issues/904))
- Crates: `fuzz/` and the crates that it tests
- Review trigger: A new parser reads data from the network, a storage device, a debug client or a Wasm guest.

## Context

Core parses data that it does not control: server responses, storage images, debug frames, crash records, configuration files, ELF images and Wasm guest arguments. A panic, an unbounded loop or an unbounded allocation in such a parser stops the device. Unit tests check only the inputs that their authors thought of. Package Manager already fuzzes its parsers with cargo-fuzz and libFuzzer (`xila-project/package_manager#91`).

## Decision

Fuzz each such parser with cargo-fuzz, libFuzzer and AddressSanitizer, as Package Manager does. Put the harnesses in `fuzz/`, a Cargo workspace of its own that depends on the Core crates by path. Only the fuzz job uses the pinned nightly compiler. A crate exposes a private parser to the harnesses only through a `fuzzing` Cargo feature, which firmware builds never enable. Run every target for 120 seconds on pull requests and for 1800 seconds each week, one CI job per target.

## Impact on the design priorities

- RAM: no cost. Firmware builds do not change.
- Flash memory: no cost. The `fuzzing` features are off in every firmware build.
- CPU time: no cost on the device. CI runs one job per target.
- Security and stability: coverage-guided exploration with a memory error detector, on every pull request that touches Core code.
- Maintainability: one more workspace with its own lockfile and seed corpus.

## Alternatives that were rejected

Property tests in the unit test suites on stable Rust: rejected because they have no coverage guidance and no AddressSanitizer build, so they miss deep states and memory errors in C code such as LittleFS and LVGL. Fuzzing through integration tests on a running system: rejected because each execution is slow and rare states stay out of reach.

## Consequences

The harnesses build only on the pinned nightly compiler, so a nightly change can break the fuzz job without breaking the firmware. A harness that needs a private function adds it to the `fuzzing` module of the crate. The seed corpus in `fuzz/seeds/` comes from the unit-test inputs and `mise run fuzz:seeds`, except four hand-written `vfs_path` seeds.

## References

- [Core #904](https://github.com/xila-project/core/issues/904)
- [Package Manager #91](https://github.com/xila-project/package_manager/issues/91)
- [`fuzz/README.md`](../../fuzz/README.md)
