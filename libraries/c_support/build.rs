//! Compiles the C code in `c/` and selects the C library names to export.
//!
//! Every target gets eyalroz/printf, with internal linkage, and the test
//! function `c_support_snprintf`. Only targets without a C library
//! (`cfg(freestanding)`) also get the standard `vsnprintf` and `snprintf`
//! names and musl's `bsearch` and `strtok_r`. On hosted targets the system C
//! library keeps these names: an executable that exports them would replace
//! the system functions for the whole process (ELF symbol interposition).

use std::{env, path::PathBuf};

const LIBRARY: &str = "c_support_format";

fn main() {
    println!("cargo:rerun-if-changed=c");
    println!("cargo:rustc-check-cfg=cfg(freestanding)");

    let operating_system = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let architecture = env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
    let freestanding =
        operating_system == "none" || (architecture == "wasm32" && operating_system == "unknown");
    if freestanding {
        println!("cargo:rustc-cfg=freestanding");
    }

    let source =
        PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR")).join("c");
    let mut build = cc::Build::new();
    build
        .cargo_metadata(false)
        // Vendored code: its warnings are not ours to fix.
        .warnings(false)
        .include(&source)
        .file(source.join("format.c"))
        // Integer, character, string and pointer conversions, with `long long`
        // for the WAMR `PRIu64` messages. No floating point, no `%n`.
        .define("PRINTF_SUPPORT_DECIMAL_SPECIFIERS", "0")
        .define("PRINTF_SUPPORT_EXPONENTIAL_SPECIFIERS", "0")
        .define("PRINTF_SUPPORT_WRITEBACK_SPECIFIER", "0")
        .define("PRINTF_SUPPORT_MSVC_STYLE_INTEGER_SPECIFIERS", "0")
        .define("PRINTF_SUPPORT_LONG_LONG", "1");

    if freestanding {
        build
            .define("XILA_EXPORT_C_LIBRARY_NAMES", None)
            .file(source.join("musl/bsearch.c"))
            .file(source.join("musl/strtok_r.c"))
            .flag("-ffreestanding");
    }
    if architecture == "xtensa" {
        build.flag("-mlongcalls");
    }
    // `cc` selects the soft-float calling convention for every bare-metal
    // 32-bit RISC-V target. The objects must match the Rust code
    // (`ilp32f` on `riscv32imafc`), or the linker rejects them.
    let target = env::var("TARGET").unwrap_or_default();
    if let Some(extensions) = target
        .split('-')
        .next()
        .and_then(|architecture| architecture.strip_prefix("riscv32"))
    {
        let interface = if extensions.contains(['d', 'g']) {
            "ilp32d"
        } else if extensions.contains('f') {
            "ilp32f"
        } else {
            "ilp32"
        };
        build
            .flag(format!("-march=rv32{extensions}"))
            .flag(format!("-mabi={interface}"));
    }
    build.compile(LIBRARY);

    let output = env::var("OUT_DIR").expect("OUT_DIR");
    println!("cargo:rustc-link-search=native={output}");
    // GNU ld, which links the Xtensa firmware, reads each archive once in link
    // order. LVGL and WAMR can come after this crate on the command line, so
    // the whole archive is linked. Section garbage collection removes the
    // functions that nothing calls.
    if freestanding {
        println!("cargo:rustc-link-lib=static:+whole-archive={LIBRARY}");
    } else {
        println!("cargo:rustc-link-lib=static={LIBRARY}");
    }
}
