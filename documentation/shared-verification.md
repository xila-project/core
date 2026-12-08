# Shared verification migration

The canonical `verification` crate now lives in [Xila-Project/package_manager](https://github.com/xila-project/package_manager/tree/main/crates/verification).

The standalone verifier probe (`tools/verification_probe`) uses the shared
SHA-256 and suite-tagged signature interfaces. Its lockfile pins the
`package_manager` revision independently of the Core workspace. The probe
checks that the verifier can link without an allocator.

To update, change the pinned commit in `tools/verification_probe/Cargo.toml`, regenerate its `Cargo.lock` file using Cargo, and rerun `mise run ci:verification` plus the representative firmware build checks. This extraction must not be merged until the complete Core validation passes.

The original in-repository source was migrated unchanged in shared [pull request #3](https://github.com/xila-project/package_manager/pull/3).
