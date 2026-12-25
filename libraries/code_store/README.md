# Immutable image store

Enable `xila/code_store`. The library uses no heap. The optional `prepare_image` feature
exposes incremental image hashes, digest fields and inspection of a reserved or
verified extent. The native installer uses it to check the placement and the
mapped bytes before activation.
Run `cargo test --locked -p xila-code-store` for the NOR flash tests and `mise run size:probe -- --code-store` for the Cortex-M4F comparison.

Give `Store::open` exclusive access to a trusted partition range with stable geometry. Erase its first 8192 bytes before the first use.
The erase size must divide 4096. The program size must divide 16 and fit one erase block.
A reservation changes no flash. `Writer::write` erases each block when its first byte arrives.
Supply chunks of at most one erase block and yield between calls: each call then erases at most one block.
Complete writes in order, with the flash rules of `Backend`. Keep execution addresses valid while the store exists.

Use one owner for store operations. A writer excludes other writers and
retirement. It does not exclude acquisitions, so programs can start during an installation.
Give `Store::retire` the digest that you recorded. It frees the extent of a damaged image too, but not the image of another owner.
`Store::next_active` gives each active image. Use it after a restart to retire the images that your records do not name.
A lease can move to another thread. Keep it until the mapping has no users.
An address and digest give no permission to execute code.
Implement `Backend::mapped` to run [native programs](../native_loader/README.md#running-from-the-code-store) from the store.

See [decision 0400](../../documentation/decisions/0400-store-immutable-images.md) for recovery, limits and the format.
