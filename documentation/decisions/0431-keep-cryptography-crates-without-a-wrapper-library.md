# 0431. Keep the cryptography crates without a wrapper library

- Status: Accepted
- Source: [Core #1010](https://github.com/xila-project/core/issues/1010)
- Date: 2026-12-25
- Crates: xila-network, xila-drivers-core, xila-authentication, xila-code-store
- Review trigger: a measurement shows that the accelerator of a board is faster, an application needs more than hashing, or a `rustls` release changes the provider interface.

## Context

Four crates of Core use cryptography crates directly: `xila-network` for TLS and the trust anchors, `xila-drivers-core` for the hash device, `xila-authentication` for passwords and `xila-code-store` for the digests of stored programs. package_manager, Applications and Platforms use some of the same crates. On 30 November 2026, one firmware image linked two versions of `sha2`, and TLS added 596,704 bytes. #1010 proposed one library that wraps all cryptography crates.

## Decision

Keep each use in its crate. Align the versions of the crates. Do not create `libraries/cryptography`.

- The boundaries that [workspace decision 0020](https://github.com/xila-project/workspace/blob/main/documentation/decisions/0020-make-cryptographic-algorithms-replaceable.md) requires exist: `subsystems/network/src/tls/crypto.rs` and `signatures.rs` for TLS, and `drivers/core/src/hash.rs` for the hash device. The other two crates use one hash each, from `sha2`.
- Xila uses the published crates. It contains no implementation of a cryptographic primitive.
- `Cargo.lock` holds one version of each primitive crate, for example `sha2` 0.11.3. A dependency update must not add a second one. `rustls-webpki` is the exception, with 0.103.17 and 0.104.0-alpha.9 ([#1011](https://github.com/xila-project/core/issues/1011)).
- Each TLS build keeps P-384. A Cargo feature that removes it saves 12,960 bytes, and a board without P-384 cannot reach `github.com` ([#1521](https://github.com/xila-project/core/issues/1521)). Before another algorithm gets a feature, measure a build without it.
- The Espressif boards use the compact SHA-2 functions in software, and no hardware unit ([Platforms #390](https://github.com/xila-project/platforms/issues/390)).

## Alternatives that were rejected

- A library `libraries/cryptography` that wraps the crates. The linker already removes the code that nothing calls, so a wrapper removes no code. It adds an interface to maintain, and package_manager cannot use it, because package_manager must not depend on Core.
- A cryptography subsystem. The operations have no state between calls and need no task. The only shared state is the access to a hardware unit, and a device already models that.

## Impact on the design priorities

- RAM and flash memory: this decision changes no code, so it changes no size. The compact SHA-2 functions already save 62,804 bytes on the WT32-SC01 and 59,336 bytes on the WT32-SC01 Plus. P-384 took 113,556 bytes of named symbols in the TLS build of 30 November 2026, with `p384` 0.13. With `p384` 0.14, a build without it is 12,960 bytes smaller (`thumbv7em-none-eabihf`, 25 December 2026).
- CPU time: no change.
- Security: a correction of a crate still needs an update in each repository that locks the crate.
- Maintainability: no additional crate and no additional interface.

## Consequences

- A review of a dependency update checks that `Cargo.lock` has no second version of a primitive crate. No automatic check does this.
- A new use of cryptography stays behind a file or a device of its own crate, as decision 0020 requires.
- A hardware unit needs a type parameter or a device at the present boundary. #1010 describes the design for the ESP32-S3.
