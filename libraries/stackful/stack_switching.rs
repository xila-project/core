// The targets on which the Core crates switch stacks with `xila-stackful`.
// Build scripts include this file, so that Rust code has this condition in one
// place. Keep it equal to the `stackful` dependency in their manifests.

/// Emit the `stack_switching` cfg on these targets. Return whether the target
/// is one of them.
pub(crate) fn declare() -> bool {
    println!("cargo:rustc-check-cfg=cfg(stack_switching)");
    let architecture = std::env::var("CARGO_CFG_TARGET_ARCH").unwrap();
    let supported = match std::env::var("CARGO_CFG_TARGET_OS").unwrap().as_str() {
        "linux" => matches!(architecture.as_str(), "x86_64" | "aarch64"),
        "none" => matches!(
            architecture.as_str(),
            "x86_64" | "aarch64" | "arm" | "riscv32" | "xtensa"
        ),
        _ => false,
    };
    if supported {
        println!("cargo:rustc-cfg=stack_switching");
    }
    supported
}
