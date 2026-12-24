//! Sets the `stack_switching` cfg.

#[path = "../../libraries/stackful/stack_switching.rs"]
mod stack_switching;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    stack_switching::declare();
}
