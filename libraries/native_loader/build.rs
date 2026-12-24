//! Sets ELF architecture checks for the firmware target.
//!
//! Stable Rust does not expose the RISC-V floating-point ABI to `cfg`.
//!
//! `cfg!(target_feature = "f")` and `"d"` are false for `riscv32imafc` because the
//! floating-point features are unstable, so the loader would reject correct hard-float
//! images and accept soft-float ones. The ABI is recovered from the target name instead.
//! Unlike `stackful`, which cares which float registers exist, the loader needs the
//! calling convention, which `-C target-feature` flags do not change.
use std::{collections::BTreeSet, env};

/// The floating-point ABI selected by `target`: `soft`, `single` or `double`.
fn target_float_abi(target: &str) -> &'static str {
    if target.starts_with("riscv32imafd")
        || target.starts_with("riscv32gc")
        || target.starts_with("riscv64gc")
    {
        "double"
    } else if target.starts_with("riscv32imaf") {
        "single"
    } else {
        "soft"
    }
}

fn main() {
    println!(
        "cargo:rustc-check-cfg=cfg(native_loader_float_abi, values(\"soft\", \"single\", \"double\"))"
    );
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=riscv_extensions.txt");
    println!("cargo:rerun-if-changed=riscv_targets.txt");
    println!("cargo:rerun-if-changed=xtensa_targets.txt");
    // The target name, for the const assertions that pin the detection per target.
    let target = env::var("TARGET").unwrap();
    println!("cargo:rustc-env=NATIVE_LOADER_TARGET={target}");
    let arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap();
    // Native images run only on these targets, which get the task and stack switching
    // crates in Cargo.toml. These features have no effect on the others.
    println!("cargo:rustc-check-cfg=cfg(shared_libraries, dynamic_loading)");
    let supported = match env::var("CARGO_CFG_TARGET_OS").unwrap().as_str() {
        "linux" => matches!(arch.as_str(), "x86_64" | "aarch64"),
        "none" => matches!(
            arch.as_str(),
            "x86_64" | "aarch64" | "arm" | "riscv32" | "xtensa"
        ),
        _ => false,
    };
    for (feature, name) in [
        ("CARGO_FEATURE_SHARED_LIBRARIES", "shared_libraries"),
        ("CARGO_FEATURE_DYNAMIC_LOADING", "dynamic_loading"),
    ] {
        if supported && env::var_os(feature).is_some() {
            println!("cargo:rustc-cfg={name}");
        }
    }
    if arch == "xtensa" {
        set_xtensa_configuration(&target);
    }
    if !arch.starts_with("riscv") {
        return;
    }
    // The target alone fixes the calling convention. `-C target-feature=+f` on
    // `riscv32imac` only makes float instructions available: images stay
    // soft-float. Feature flags therefore never change the expected ABI.
    let abi = target_float_abi(&target);
    println!("cargo:rustc-cfg=native_loader_float_abi=\"{abi}\"");
    if arch == "riscv32" {
        let features = target_extensions(&target, abi);
        println!("cargo:rustc-env=NATIVE_LOADER_RISCV_FEATURES={features}");
    }
}

/// Add each extension of riscv_extensions.txt whose requirements `features` has.
/// See that file for the rule format, shared with tools/sdk/build.py.
fn apply_rules(features: &mut BTreeSet<String>) {
    for line in include_str!("riscv_extensions.txt").lines() {
        let rule = line.split('#').next().unwrap_or_default();
        let mut names = rule.split_ascii_whitespace();
        let Some(extension) = names.next() else {
            continue;
        };
        if names.all(|required| features.contains(required)) {
            features.insert(extension.to_owned());
        }
    }
}

/// The base extensions that riscv_targets.txt declares for `target`, if it lists it.
/// See that file for the format, shared with tools/sdk/build.py.
fn declared_extensions(target: &str) -> Option<BTreeSet<String>> {
    include_str!("riscv_targets.txt").lines().find_map(|line| {
        let rule = line.split('#').next().unwrap_or_default();
        let mut names = rule.split_ascii_whitespace();
        (names.next() == Some(target)).then(|| {
            let mut declared: BTreeSet<_> = names.map(str::to_owned).collect();
            apply_rules(&mut declared);
            declared
        })
    })
}

// Cargo supplies stable target features after Rust applies the target defaults and flags.
// On stable Rust, F and D are absent from that list even when they are enabled.
fn target_extensions(target: &str, abi: &str) -> String {
    let configured = env::var("CARGO_CFG_TARGET_FEATURE").unwrap_or_default();
    let mut features: BTreeSet<String> = configured
        .split(',')
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .collect();
    let embedded = env::var("CARGO_CFG_TARGET_ABI").is_ok_and(|abi| abi == "ilp32e");
    features.insert((if embedded { "e" } else { "i" }).to_owned());
    if abi == "single" || abi == "double" {
        features.insert("f".to_owned());
    }
    if abi == "double" {
        features.insert("d".to_owned());
    }
    let flags = env::var("CARGO_ENCODED_RUSTFLAGS").unwrap_or_default();
    let mut flagged = false;
    for flag in flags.split('\x1f').filter_map(|flag| {
        flag.trim_start_matches("-C")
            .trim_start()
            .strip_prefix("target-feature=")
    }) {
        flagged = true;
        for feature in flag.split(',') {
            match feature {
                "+f" => {
                    features.insert("f".to_owned());
                }
                "+d" => {
                    features.extend(["d".to_owned(), "f".to_owned()]);
                }
                "-f" => {
                    features.remove("f");
                    features.remove("d");
                }
                "-d" => {
                    features.remove("d");
                }
                _ => {}
            }
        }
    }
    apply_rules(&mut features);
    // The SDK verification accepts exactly the declared extensions. The loader must
    // accept all of them, and only them unless the firmware adds target features.
    if let Some(declared) = declared_extensions(target) {
        let missing: Vec<_> = declared.difference(&features).collect();
        let extra: Vec<_> = features.difference(&declared).collect();
        assert!(
            missing.is_empty() && (flagged || extra.is_empty()),
            "riscv_targets.txt and the loader build differ for {target}: \
             the loader lacks {missing:?} and adds {extra:?}"
        );
    }
    features.into_iter().collect::<Vec<_>>().join(",")
}

fn set_xtensa_configuration(target: &str) {
    // The target alone fixes the call ABI, so xtensa_targets.txt is the only source.
    // Do not compare it with the `windowed` target feature: the Xtensa 1.100 compiler
    // does not report that feature in `cfg`, and it does not accept
    // `-C target-feature=+windowed`. See https://github.com/xila-project/core/issues/1174.
    let (abi, literals) = include_str!("xtensa_targets.txt")
        .lines()
        .find_map(|line| {
            let mut fields = line.split('#').next()?.split_ascii_whitespace();
            if fields.next()? != target {
                return None;
            }
            Some((fields.next().unwrap(), fields.next().unwrap()))
        })
        .unwrap_or_else(|| panic!("xtensa_targets.txt declares no configuration for {target}"));
    assert_eq!(
        literals, "0",
        "the Xtensa loader requires PC-relative literals"
    );
    println!("cargo:rustc-env=NATIVE_LOADER_XTENSA_CONFIGURATION={abi}{literals}");
}
