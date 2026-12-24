# Immutable image store

Enable `xila/code_store` for the host experiment. The library uses no heap.
Run `cargo test --locked -p xila-code-store` for the NOR flash backend and
`mise run size:probe -- --code-store` for the Cortex-M4F comparison.

Give `Store::open` exclusive access to a trusted partition range. Keep its
geometry stable. The erase size must divide 4096. The program size must
divide 16 and fit one erase block. The backend must complete writes in
order. It must keep execution addresses valid while the store exists.

Use one owner for store operations. A writer excludes other operations.
A lease can move to another thread. Keep it until the mapping has no users.
An address and digest give no permission to execute code.

See [decision 0400](../../documentation/decisions/0400-store-immutable-images.md)
for recovery, limits and the proposed format.
