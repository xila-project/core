#![warn(unreachable_pub, clippy::wildcard_imports)]

// Only the tests call the crate, but it must stay a normal dependency: the build
// script reads its include directory.
use abi_application as _;

#[cfg(test)]
mod tests;
