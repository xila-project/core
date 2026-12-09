# Verifier link and size probes

This standalone workspace links `xila-package-verification` without `std`, `alloc` or a
global allocator. It retains runtime inputs for hashing and strict signature
verification with suite-tagged keys and signatures. The exported unsafe `probe` is **not runnable firmware**: Cortex-M
has no vector table, board memory map, initialization or interrupts. ELF section
sizes are linked algorithm/probe footprints, not complete firmware Flash budgets.

Install the targets using the compiler that runs Cargo:

```sh
rustup target add thumbv7em-none-eabi wasm32-unknown-unknown wasm32-wasip1
bash tools/verification_probe/check.sh thumbv7em-none-eabi
COMPACT_SHA2=1 bash tools/verification_probe/check.sh thumbv7em-none-eabi
bash tools/verification_probe/check.sh wasm32-unknown-unknown
bash tools/verification_probe/check.sh x86_64-unknown-linux-gnu
```

The script links separate builds for the empty, SHA-256 and Ed25519 profiles.
It also links SHA-256 with Ed25519, with and without Dalek's precomputed tables,
and SHA-256 with the optional `slh-dsa-sha2-128s` feature. That feature adds
support for SLH-DSA-SHA2-128s and the Ed25519 hybrid. The script checks that the
build that requires an allocator fails. Target
tools are not installed by the scripts. `llvm-size`, when available, prints ELF
allocated section totals. Inspect `.text`, `.rodata`, `.data`, `.bss` separately
with `llvm-size -A` / `llvm-readelf -S`; the Berkeley `text` total includes read-only
tables and metadata, not instructions alone. Native PIE/linker padding and CPU
dispatch differ from Cortex-M; do not use native BSS as verifier working RAM.
Output is under `target/verification-probe` (or `$CARGO_TARGET_DIR`). Compact and
default runs reuse the same artifact paths, so retain logs before the next run.

`COMPACT_SHA2=1` adds only probe-target rustflags:
`--cfg sha2_backend="soft" --cfg sha2_backend_soft="compact"`.
The core library never sets backend flags. `fast` exists only on this measurement
tool and enables Dalek's precomputed tables; it is not enabled in the library.
Probe release settings are `opt-level=z`, LTO, one codegen unit, panic abort.
The probe deliberately exposes pointers so the compiler cannot replace verification
with a known result; callers must uphold the documented safety contract.

Native microbenchmark tools have moved to the shared `package_manager` repository, alongside the library and its examples. Run its benchmark commands from that workspace, not from Xila Core.

To check the verifier with Rust 1.100 independently of unrelated workspace
manifests, run:

```sh
cargo +1.100.0 check --locked --release --manifest-path tools/verification_probe/Cargo.toml --features sha256,ed25519
```

This is a compiler check, not a link proof or a test suite on Rust 1.100.
