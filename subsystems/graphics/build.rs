#[path = "build/cache.rs"]
mod cache;
#[path = "build/catalogs.rs"]
mod catalogs;
#[path = "build/config.rs"]
mod config;
#[path = "build/fonts.rs"]
mod fonts;
#[path = "build/generate.rs"]
mod generate;
#[path = "build/keyboard.rs"]
mod keyboard;

use std::{
    env, fs,
    path::{Path, PathBuf},
};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=build");
    for variable in [
        "EMBEDDED_I18N_LOCALE",
        generate::TEXT_SIZES_VARIABLE,
        "PATH",
        "NODE_OPTIONS",
        "NODE_PATH",
        "XILA_LV_FONT_CONV_DIR",
        "XILA_FONT_CATALOG_ROOTS",
        "XILA_JAPANESE_FONT_PATH",
        "DEP_LV_CONFIG_PATH",
        "DEP_LVGL_RUST_SYS_INCLUDE_PATHS",
        "DEP_LVGL_RUST_SYS_DEFINES",
        "DEP_LVGL_RUST_SYS_CFLAGS",
        "DEP_LVGL_RUST_SYS_COMPILER_FLAGS",
        "DEP_LVGL_RUST_SYS_TARGET",
        "DEP_LVGL_RUST_SYS_BINDINGS",
    ] {
        println!("cargo:rerun-if-env-changed={variable}");
    }
    if let Some(config_dir) = env::var_os("DEP_LV_CONFIG_PATH") {
        println!(
            "cargo:rerun-if-changed={}",
            PathBuf::from(config_dir).join("lv_conf.h").display()
        );
    }

    emit_lvgl_heap_cfg();
    emit_call_table();
    compile_format_hooks();
    if env::var_os("CARGO_FEATURE_USER_INTERFACE_INSPECTION").is_some() {
        let source = "c/capture.c";
        println!("cargo:rerun-if-changed={source}");
        lvgl_build().file(source).compile("xila_graphics_capture");
    }

    let root = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("manifest dir"));
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo OUT_DIR"));
    println!(
        "cargo:rerun-if-changed={}",
        root.join("Cargo.toml").display()
    );
    let (locale, fallback) = config::read(
        &root.join("Cargo.toml"),
        env::var("EMBEDDED_I18N_LOCALE").ok(),
    );
    let alphabets = fonts::feature_alphabets(
        fonts::ALPHABETS
            .iter()
            .map(|alphabet| alphabet.feature)
            .filter(|feature| {
                env::var_os(format!("CARGO_FEATURE_{}", feature.to_ascii_uppercase())).is_some()
            }),
    )
    .unwrap_or_else(|error| panic!("{error}"));
    let catalog_font = fonts::catalog_font(&locale, &fallback).map(|name| {
        if name == "SourceHanSansJP-Regular.otf" {
            env::var_os("XILA_JAPANESE_FONT_PATH")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(name))
        } else {
            PathBuf::from(name)
        }
    });
    // The characters of the selected catalogs always get a glyph, also when
    // a catalog uses a sign outside the alphabets.
    println!(
        "cargo:rerun-if-changed={}",
        root.join("../../Cargo.toml").display()
    );
    let mut catalog_roots = vec![root.join("../..")];
    if let Some(extra) = env::var_os("XILA_FONT_CATALOG_ROOTS") {
        catalog_roots.extend(env::split_paths(&extra));
    }
    let catalog_roots: Vec<&Path> = catalog_roots.iter().map(PathBuf::as_path).collect();
    let mut symbols = catalogs::collect_multiple(&catalog_roots, &[&locale, &fallback])
        .unwrap_or_else(|error| panic!("Could not read the translation catalogs: {error}"));
    catalogs::extend_with_date_time(&mut symbols, &[&locale, &fallback]);
    for directory in &symbols.directories {
        println!("cargo:rerun-if-changed={}", directory.display());
    }
    let active = fonts::with_characters(
        &fonts::effective_ranges(&locale, &fallback, &alphabets)
            .unwrap_or_else(|error| panic!("{error}")),
        &symbols.other,
    );
    symbols.other.clear();
    emit_keyboard(&out, &locale, &active);
    let configured_converter = env::var_os("XILA_LV_FONT_CONV_DIR").map(PathBuf::from);
    let converter_dir = generate::converter_directory(&root, configured_converter.as_deref());
    let converter = converter_dir.join("lv_font_conv.js");
    assert!(
        converter.is_file(),
        "Font converter not found at {}. Install workspace dependencies with `npm ci`.",
        converter.display()
    );
    let node =
        generate::node_path(&env::var_os("PATH").unwrap_or_default()).expect("Node.js executable");
    let (identity, inputs) =
        generate::common_inputs(&root, &node, &converter_dir).expect("font generation inputs");
    for path in inputs {
        println!("cargo:rerun-if-changed={}", path.display());
    }
    let terminal_font = root.join("fonts").join(generate::TERMINAL_FONT_FILE);
    let terminal_digest = cache::file_digest(&terminal_font)
        .unwrap_or_else(|error| panic!("Could not hash {}: {error}", terminal_font.display()));
    assert_eq!(
        terminal_digest,
        generate::TERMINAL_FONT_CACHE_DIGEST,
        "Unexpected terminal font digest for {} (must be plain Unscii without GNU Unifont)",
        terminal_font.display()
    );

    let sizes = generate::text_sizes(env::var(generate::TEXT_SIZES_VARIABLE).ok().as_deref())
        .unwrap_or_else(|error| panic!("{error}"));
    let mut sources = Vec::new();
    let mut generated = 0;
    let mut reused = 0;
    let output = out.join("generated_fonts");
    let plan = match &catalog_font {
        Some(catalog_font) => generate::sources_with_locale_catalogs(
            &root,
            &output,
            sizes,
            &active,
            &identity,
            Some(&symbols),
            catalog_font,
        ),
        None => generate::sources(&root, &output, sizes, &active, &identity),
    }
    .expect("font source plan");
    for source in plan {
        if generate::generate(&source, &node, &converter)
            .unwrap_or_else(|error| panic!("Could not generate {}: {error}", source.name))
        {
            generated += 1;
        } else {
            reused += 1;
        }
        for path in &source.inputs {
            println!("cargo:rerun-if-changed={}", path.display());
        }
        println!("cargo:rerun-if-changed={}", source.path.display());
        println!(
            "cargo:rerun-if-changed={}",
            source.path.with_extension("c.json").display()
        );
        sources.push(source.path);
    }
    println!("cargo:warning=Font sources: generated {generated}, reused {reused}");
    // Plain output, kept in the build script log for size reviews.
    println!(
        "Font sizes {sizes:?}, glyph set {}: {}",
        generate::variant_id(&active),
        embedded_i18n::format_ranges(&active)
    );
    compile_font_archive(&out, &sources);
}

/// Write the default layout and the accent pages of the on-screen keyboard.
fn emit_keyboard(out: &Path, locale: &str, glyphs: &[std::ops::Range<u32>]) {
    println!("cargo:rustc-check-cfg=cfg(keyboard_accents)");
    let enabled = |feature| env::var_os(format!("CARGO_FEATURE_KEYBOARD_{feature}")).is_some();
    if !enabled("LAYOUTS") {
        return;
    }
    let accents = keyboard::accents(glyphs).filter(|_| enabled("ACCENTS"));
    if accents.is_some() {
        println!("cargo:rustc-cfg=keyboard_accents");
    }
    let layout = keyboard::default_layout(locale, enabled("AZERTY"), enabled("QWERTZ"));
    let path = out.join("keyboard.rs");
    fs::write(&path, keyboard::source(layout, accents.as_ref()))
        .unwrap_or_else(|error| panic!("Could not write {}: {error}", path.display()));
}

fn compile_font_archive(out: &Path, sources: &[PathBuf]) {
    let mut build = lvgl_build();
    let target = required_metadata("DEP_LVGL_RUST_SYS_TARGET");
    // Archivers may replace named members without removing old, differently
    // named ones. Always recreate the archive from the explicit current plan.
    let archive = out.join(if target.contains("msvc") {
        "font_assets.lib"
    } else {
        "libfont_assets.a"
    });
    match fs::remove_file(&archive) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => panic!("Could not replace {}: {error}", archive.display()),
    }
    build.files(sources).compile("font_assets");
}

/// LVGL's `lv_snprintf` and `lv_vsnprintf`, in C (see `c/format.c`).
///
/// LVGL's archive comes after this crate on the link line, and GNU ld, which
/// links the Xtensa firmware, reads each archive once in link order. The whole
/// archive is therefore linked, or LVGL's references would stay undefined.
fn compile_format_hooks() {
    const LIBRARY: &str = "graphics_format";
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("c/format.c");
    println!("cargo:rerun-if-changed={}", source.display());
    lvgl_build()
        .cargo_metadata(false)
        .file(source)
        .compile(LIBRARY);
    let out = env::var("OUT_DIR").expect("Cargo OUT_DIR");
    println!("cargo:rustc-link-search=native={out}");
    println!("cargo:rustc-link-lib=static:+whole-archive={LIBRARY}");
}

fn required_metadata(name: &str) -> String {
    env::var(name)
        .unwrap_or_else(|_| panic!("Required {name} metadata is missing from lvgl_rust_sys build"))
}

/// Use exactly the same includes, defines, compiler flags and target as LVGL.
fn lvgl_build() -> cc::Build {
    let include_paths = required_metadata("DEP_LVGL_RUST_SYS_INCLUDE_PATHS");
    let defines = required_metadata("DEP_LVGL_RUST_SYS_DEFINES");
    let cflags = required_metadata("DEP_LVGL_RUST_SYS_CFLAGS");
    let compiler_flags = required_metadata("DEP_LVGL_RUST_SYS_COMPILER_FLAGS");
    let target = required_metadata("DEP_LVGL_RUST_SYS_TARGET");

    let mut build = cc::Build::new();
    build.target(&target).warnings(true);
    // Target compiler flags from lvgl-rust-sys (such as RISC-V `-march`/`-mabi`
    // and Xtensa `-mlongcalls`), so font objects match LVGL.
    for flag in compiler_flags.split_whitespace() {
        build.flag(flag);
    }
    for include in include_paths.split(';').filter(|path| !path.is_empty()) {
        build.include(include);
    }
    for entry in defines
        .split(';')
        .chain(cflags.split(','))
        .filter(|entry| !entry.is_empty())
    {
        let mut parts = entry.splitn(2, '=');
        let name = parts.next().expect("non-empty define");
        build.define(name, parts.next());
    }
    build
}

/// Query the selected C configuration, including a consumer's replacement
/// lv_conf.h. Target inference would disagree with board-specific headers.
///
/// Also warn when the header does not set the assertion handler of Xila
/// (record 0364): LVGL would then loop for ever on a failed allocation.
fn emit_lvgl_heap_cfg() {
    println!("cargo:rustc-check-cfg=cfg(lvgl_system_heap)");
    let probe = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo OUT_DIR")).join("lvgl_heap.c");
    fs::write(
        &probe,
        r#"#include <lvgl.h>
#if LV_USE_STDLIB_MALLOC == LV_STDLIB_CUSTOM
XILA_SELECTED_SYSTEM_HEAP
#elif LV_USE_STDLIB_MALLOC != LV_STDLIB_BUILTIN
#error Unsupported LVGL allocator
#endif
XILA_ASSERT_HANDLER LV_ASSERT_HANDLER
"#,
    )
    .expect("write LVGL allocator probe");
    let expanded = lvgl_build().file(probe).expand();
    let expanded = String::from_utf8(expanded).expect("C preprocessor output");
    if expanded
        .lines()
        .any(|line| line.trim() == "XILA_SELECTED_SYSTEM_HEAP")
    {
        println!("cargo:rustc-cfg=lvgl_system_heap");
    }
    let handler_is_set = expanded.lines().any(|line| {
        line.trim_start().starts_with("XILA_ASSERT_HANDLER")
            && line.contains("xila_lvgl_assertion_failed")
    });
    if !handler_is_set {
        println!(
            "cargo:warning=The selected lv_conf.h does not define LV_ASSERT_HANDLER as \
             xila_lvgl_assertion_failed. A failed LVGL allocation hangs the graphics task (record 0364)."
        );
    }
}

/// The executor's call table, generated from the same catalog and ABI
/// declaration the guest bindings use. The catalog comes from the bindings
/// `lvgl_rust_sys` already generated for this target, so no second bindgen
/// pass (and no host LVGL build) runs for it.
fn emit_call_table() {
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo OUT_DIR")).join("call_table.rs");
    let bindings = required_metadata("DEP_LVGL_RUST_SYS_BINDINGS");
    println!("cargo:rerun-if-changed={bindings}");
    let bindings = fs::read_to_string(&bindings)
        .unwrap_or_else(|error| panic!("Could not read the LVGL bindings {bindings}: {error}"));
    let source = graphics_bindgen::executor::source(&bindings)
        .unwrap_or_else(|error| panic!("Could not generate the graphics call table: {error}"));
    fs::write(&out, source)
        .unwrap_or_else(|error| panic!("Could not write {}: {error}", out.display()));
}
