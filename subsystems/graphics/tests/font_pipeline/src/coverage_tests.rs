//! Each character of the localized text of Core has a glyph in the generated
//! interface font and terminal font of its locale.
//!
//! `lv_font_conv` silently drops a requested character that the source font
//! does not have. Thus the test reads the glyphs of the generated fonts, not
//! the requested glyph set.

use super::{catalogs, config, fonts, generate};
use std::{
    collections::BTreeSet,
    env, fs,
    path::{Path, PathBuf},
};

/// One font for each source: the sizes of a source have the same glyphs.
const CHECKED_FONTS: [&str; 2] = ["xila_font_medium", "xila_font_monospace_medium"];

/// The code points of a generated font. The converter writes a comment
/// `/* U+XXXX "c" */` before the bitmap of each glyph.
fn glyphs(source: &Path) -> BTreeSet<u32> {
    fs::read_to_string(source)
        .unwrap()
        .lines()
        .filter_map(|line| line.trim_start().strip_prefix("/* U+"))
        .filter_map(|line| u32::from_str_radix(line.split_whitespace().next()?, 16).ok())
        .collect()
}

/// Flatten a catalog into `(key, text)`.
fn strings(key: String, value: &serde_json::Value, output: &mut Vec<(String, String)>) {
    match value {
        serde_json::Value::String(text) => output.push((key, text.clone())),
        serde_json::Value::Object(children) => {
            for (segment, child) in children {
                let key = match key.as_str() {
                    "" => segment.clone(),
                    _ => format!("{key}.{segment}"),
                };
                strings(key, child, output);
            }
        }
        _ => panic!("Non-string translation for {key:?}"),
    }
}

/// Each text that a build of `locale` can show, with the place it comes from.
fn texts(directories: &[PathBuf], locale: &str, fallback: &str) -> Vec<(String, String)> {
    let mut output = Vec::new();
    for locale in catalogs::expand_locales(&[locale, fallback]) {
        for directory in directories {
            let catalog = directory.join(format!("{locale}.json"));
            if catalog.is_file() {
                let value = serde_json::from_str(&fs::read_to_string(&catalog).unwrap()).unwrap();
                let mut entries = Vec::new();
                strings(String::new(), &value, &mut entries);
                output.extend(
                    entries
                        .into_iter()
                        .map(|(key, text)| (format!("{}: {key}", catalog.display()), text)),
                );
            }
        }
        output.extend(
            catalogs::date_time_texts(&locale)
                .map(|text| (format!("date and time names of {locale}"), text.to_owned())),
        );
    }
    output
}

/// The locales that have a catalog.
fn shipped_locales(directories: &[PathBuf]) -> BTreeSet<String> {
    directories
        .iter()
        .flat_map(|directory| fs::read_dir(directory).unwrap())
        .filter_map(|entry| {
            let name = entry.unwrap().file_name().into_string().unwrap();
            name.strip_suffix(".json").map(str::to_owned)
        })
        .collect()
}

#[test]
fn each_catalog_character_has_a_glyph_in_the_fonts_of_its_locale() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let graphics = manifest.join("../..");
    let core = graphics.join("../..");
    let output = manifest.join("target/glyph-coverage");
    let node = generate::node_path(&env::var_os("PATH").unwrap_or_default()).unwrap();
    let configured = env::var_os("XILA_LV_FONT_CONV_DIR").map(PathBuf::from);
    let converter_directory = generate::converter_directory(&graphics, configured.as_deref());
    let (identity, _) =
        generate::common_inputs(&graphics, &node, &converter_directory).expect("run `npm ci`");

    let directories = catalogs::collect(&core, &["en"]).unwrap().directories;
    let locales = shipped_locales(&directories);
    assert!(locales.contains("en") && locales.len() > 1);

    let mut missing = Vec::new();
    for locale in &locales {
        let (locale, fallback) = config::read(&graphics.join("Cargo.toml"), Some(locale.clone()));
        let (ranges, symbols) = generate::glyph_set(&locale, &fallback, &[], &[&core]).unwrap();
        let sizes = generate::DEFAULT_TEXT_SIZES;
        let plan = match fonts::catalog_font(&locale, &fallback) {
            Some(font) => {
                assert!(
                    graphics.join("fonts").join(font).is_file(),
                    "{font} is missing: run tools/localization/fetch-japanese-font.sh"
                );
                generate::sources_with_locale_catalogs(
                    &graphics,
                    &output,
                    sizes,
                    &ranges,
                    &identity,
                    Some(&symbols),
                    Path::new(font),
                )
            }
            None => generate::sources(&graphics, &output, sizes, &ranges, &identity),
        }
        .unwrap();
        let texts = texts(&directories, &locale, &fallback);
        for name in CHECKED_FONTS {
            let source = plan.iter().find(|source| source.name == name).unwrap();
            generate::generate(source, &node, &converter_directory.join("lv_font_conv.js"))
                .unwrap();
            let glyphs = glyphs(&source.path);
            assert!(glyphs.contains(&u32::from('A')), "no glyph list in {name}");
            for (place, text) in &texts {
                for character in text.chars().filter(|c| !c.is_control()) {
                    if !glyphs.contains(&u32::from(character)) {
                        missing.push(format!(
                            "{locale}, {name}: {character:?} (U+{:04X}) in {place}: {text:?}",
                            u32::from(character)
                        ));
                    }
                }
            }
        }
    }
    assert!(
        missing.is_empty(),
        "{} characters have no glyph:\n{}",
        missing.len(),
        missing.join("\n")
    );
}
