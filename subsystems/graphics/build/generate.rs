//! Build-only font generation for the glyph set of the build; src/fonts.rs
//! and the LVGL configuration reference the fixed symbol names.

use super::cache;
use super::catalogs::{self, CatalogSymbols};
use super::fonts::{self, Alphabet};
use embedded_i18n::format_ranges;
use std::{
    env,
    ffi::OsString,
    fs, io,
    ops::Range,
    path::{Path, PathBuf},
    process::Command,
};

pub const TERMINAL_FONT_FILE: &str = "unscii-16.woff";
// Cache digest includes the input length before the font bytes.
pub const TERMINAL_FONT_CACHE_DIGEST: &str =
    "73130f3a8f04dde862d57f15e86aeeb287146f1676ff6eddb5fb614c05848493";

/// The environment variable that sets the sizes of the proportional fonts.
pub const TEXT_SIZES_VARIABLE: &str = "XILA_FONT_SIZES";
/// Line sizes of the small, medium, large and extra large font, in pixels.
pub type TextSizes = [u8; 4];
pub const DEFAULT_TEXT_SIZES: TextSizes = [10, 14, 18, 28];
const TEXT_SIZE_LIMITS: Range<u8> = 8..65;

/// Read the text sizes, for example `12,16,20,28`.
pub fn text_sizes(value: Option<&str>) -> Result<TextSizes, String> {
    let Some(value) = value.filter(|value| !value.trim().is_empty()) else {
        return Ok(DEFAULT_TEXT_SIZES);
    };
    let sizes = value
        .split(',')
        .map(|size| size.trim().parse::<u8>())
        .collect::<Result<Vec<_>, _>>()
        .ok()
        .and_then(|sizes| TextSizes::try_from(sizes).ok())
        .filter(|sizes| {
            sizes.iter().all(|size| TEXT_SIZE_LIMITS.contains(size))
                && sizes.windows(2).all(|pair| pair[0] < pair[1])
        });
    sizes.ok_or_else(|| {
        format!(
            "{TEXT_SIZES_VARIABLE} must hold four increasing sizes from {} to {}, not {value:?}",
            TEXT_SIZE_LIMITS.start,
            TEXT_SIZE_LIMITS.end - 1
        )
    })
}

const TEXT_FONT_FILE: &str = "Montserrat-Regular.ttf";

/// Symbol name, size, file and icons of each font. The names state the role
/// of the font and not its size, because the build selects the size.
fn fonts(
    [small, medium, large, extra_large]: TextSizes,
) -> [(&'static str, u8, &'static str, bool); 6] {
    [
        ("xila_font_small", small, TEXT_FONT_FILE, true),
        ("xila_font_medium", medium, TEXT_FONT_FILE, true),
        ("xila_font_large", large, TEXT_FONT_FILE, true),
        ("xila_font_extra_large", extra_large, TEXT_FONT_FILE, true),
        ("xila_font_monospace_small", 8, TERMINAL_FONT_FILE, false),
        ("xila_font_monospace_medium", 16, TERMINAL_FONT_FILE, false),
    ]
}
const ICON_FILE: &str = "FontAwesome5-Solid+Brands+Regular.woff";
const ICON_RANGES: &[u32] = &[
    61441, 61448, 61451, 61452, 61452, 61453, 61457, 61459, 61461, 61465, 61468, 61473, 61478,
    61479, 61480, 61502, 61512, 61515, 61516, 61517, 61521, 61522, 61523, 61524, 61543, 61544,
    61550, 61552, 61553, 61556, 61559, 61560, 61561, 61563, 61587, 61589, 61636, 61637, 61639,
    61671, 61674, 61683, 61724, 61732, 61787, 61931, 62016, 62017, 62018, 62019, 62020, 62087,
    62099, 62212, 62189, 62810, 63231, 63426, 63650,
];

/// The glyph ranges of a build and its catalog characters. The ranges hold
/// each catalog character outside CJK, so `other` of the symbols is empty.
pub fn glyph_set(
    locale: &str,
    fallback: &str,
    alphabets: &[&Alphabet],
    catalog_roots: &[&Path],
) -> Result<(Vec<Range<u32>>, CatalogSymbols), String> {
    let mut symbols = catalogs::collect_multiple(catalog_roots, &[locale, fallback])
        .map_err(|error| format!("Could not read the translation catalogs: {error}"))?;
    catalogs::extend_with_date_time(&mut symbols, &[locale, fallback]);
    let ranges = fonts::with_characters(
        &fonts::effective_ranges(locale, fallback, alphabets)?,
        &symbols.other,
    );
    symbols.other.clear();
    Ok((ranges, symbols))
}

/// Directory name of a glyph set in the generated font cache. A digest keeps
/// the name short: alphabet sets have one range for each letter.
pub fn variant_id(ranges: &[Range<u32>]) -> String {
    let ranges = format_ranges(ranges);
    let digest = cache::digest(&[ranges.as_bytes()]);
    format!("r{}", &digest[..16])
}

const BASIC_LATIN: Range<u32> = 0x20..0x7f;

/// Converter arguments for a glyph set. `lv_font_conv` rejects a range when
/// the font has no glyph in it, but accepts a symbol list with some missing
/// glyphs. Unscii, for example, has no U+201A or U+0490. So only printable
/// ASCII, which every font has, is a range; the other code points are one
/// symbol list, and LVGL draws a placeholder for the glyphs a font lacks.
pub fn glyph_arguments(ranges: &[Range<u32>]) -> Vec<OsString> {
    let mut ascii = Vec::new();
    let mut symbols = String::new();
    for range in ranges {
        let start = range.start.max(BASIC_LATIN.start);
        let end = range.end.min(BASIC_LATIN.end);
        if start < end {
            ascii.push(start..end);
        }
        symbols.extend(
            range
                .clone()
                .filter(|code_point| !BASIC_LATIN.contains(code_point))
                .filter_map(char::from_u32),
        );
    }
    let mut arguments = Vec::new();
    if !ascii.is_empty() {
        arguments.extend(["-r".into(), format_ranges(&ascii).into()]);
    }
    if !symbols.is_empty() {
        arguments.extend(["--symbols".into(), symbols.into()]);
    }
    arguments
}

#[derive(Debug, PartialEq, Eq)]
pub struct Source {
    pub name: String,
    pub path: PathBuf,
    pub identity: String,
    pub arguments: Vec<OsString>,
    pub inputs: Vec<PathBuf>,
}

pub fn sources_with_locale_catalogs(
    root: &Path,
    output: &Path,
    sizes: TextSizes,
    ranges: &[Range<u32>],
    common: &str,
    symbols: Option<&CatalogSymbols>,
    catalog_font: &Path,
) -> io::Result<Vec<Source>> {
    let variant = variant_id(ranges);
    // The locale's ranges are used for stable variant names, but the enormous
    // CJK and kana ranges must be replaced by only the catalog's used glyphs.
    // Hiragana and katakana merge into one contiguous range in effective_ranges.
    let subset_ranges = [embedded_i18n::CJK_UNIFIED_IDEOGRAPHS, 0x3040..0x3100];
    let generated_ranges = ranges
        .iter()
        .filter(|range| {
            symbols.is_none()
                || !subset_ranges
                    .iter()
                    .any(|subset| range.start >= subset.start && range.end <= subset.end)
        })
        .cloned()
        .collect::<Vec<_>>();
    fonts(sizes)
        .into_iter()
        .map(|(name, size, file, icons)| {
            // One glyph set per build, so the symbol names are fixed. The
            // LVGL configuration names the medium font as its default font.
            let name = name.to_string();
            let font = root.join("fonts").join(file);
            let mut inputs = vec![font.clone()];
            let mut arguments = [
                "--bpp",
                "4",
                "--size",
                &size.to_string(),
                "--no-compress",
                "--stride",
                "0",
                "--align",
                "1",
                "--font",
            ]
            .map(OsString::from)
            .to_vec();
            arguments.push(font.into_os_string());
            arguments.extend(glyph_arguments(&generated_ranges));
            if let Some(symbols) = symbols {
                if !symbols.other.is_empty() {
                    arguments.extend(["--symbols".into(), symbols.other.clone().into()]);
                }
                if !symbols.cjk.is_empty() {
                    // CJK glyphs come from Source Han Sans for both proportional
                    // and terminal fonts so Unscii never pulls in Unifont glyphs
                    // and full-width CJK glyphs retain their native advance.
                    let cjk_font = if catalog_font.is_absolute() {
                        catalog_font.to_path_buf()
                    } else {
                        root.join("fonts").join(catalog_font)
                    };
                    inputs.push(cjk_font.clone());
                    arguments.extend([
                        "--font".into(),
                        cjk_font.into_os_string(),
                        "--symbols".into(),
                        symbols.cjk.clone().into(),
                    ]);
                }
            }
            if icons {
                let icon = root.join("fonts").join(ICON_FILE);
                inputs.push(icon.clone());
                arguments.extend([
                    "--font".into(),
                    icon.into_os_string(),
                    "-r".into(),
                    ICON_RANGES
                        .iter()
                        .chain((cfg!(feature = "file_browser_grid")).then_some(&61449))
                        .map(u32::to_string)
                        .collect::<Vec<_>>()
                        .join(",")
                        .into(),
                ]);
            }
            arguments.extend([
                "--format".into(),
                "lvgl".into(),
                "--lv-font-name".into(),
                name.clone().into(),
            ]);
            let input_hash = cache::input_digest(&inputs)?;
            let mut fields = vec![common.as_bytes(), input_hash.as_bytes()];
            fields.extend(arguments.iter().map(|arg| arg.as_encoded_bytes()));
            let identity = cache::digest(&fields);
            let path = output
                .join(&variant)
                .join(&identity)
                .join(format!("{name}.generated.c"));
            Ok(Source {
                name,
                path,
                identity,
                arguments,
                inputs,
            })
        })
        .collect()
}

pub fn sources_with_catalogs(
    root: &Path,
    output: &Path,
    sizes: TextSizes,
    ranges: &[Range<u32>],
    common: &str,
    symbols: Option<&CatalogSymbols>,
) -> io::Result<Vec<Source>> {
    sources_with_locale_catalogs(
        root,
        output,
        sizes,
        ranges,
        common,
        symbols,
        Path::new("SourceHanSansSC-Regular.otf"),
    )
}

pub fn sources(
    root: &Path,
    output: &Path,
    sizes: TextSizes,
    ranges: &[Range<u32>],
    common: &str,
) -> io::Result<Vec<Source>> {
    sources_with_catalogs(root, output, sizes, ranges, common, None)
}

pub fn node_path(paths: &std::ffi::OsStr) -> io::Result<PathBuf> {
    env::split_paths(paths)
        .map(|path| path.join(if cfg!(windows) { "node.exe" } else { "node" }))
        .find(|path| path.is_file())
        .ok_or_else(|| {
            io::Error::other("Node.js not found in PATH; install Node.js and run npm ci")
        })
}

pub fn converter_directory(root: &Path, configured: Option<&Path>) -> PathBuf {
    configured
        .map(Path::to_path_buf)
        .unwrap_or_else(|| root.join("../../node_modules/lv_font_conv"))
}

pub fn common_inputs(
    root: &Path,
    node: &Path,
    converter: &Path,
) -> io::Result<(String, Vec<PathBuf>)> {
    let mut inputs = cache::converter_inputs(converter)?;
    inputs.extend(
        [
            "build.rs",
            "build/fonts.rs",
            "build/cache.rs",
            "build/catalogs.rs",
            "build/generate.rs",
            "../../package-lock.json",
        ]
        .map(|path| root.join(path)),
    );
    inputs.push(node.to_path_buf());
    // Watch the PATH entry as well as its target when Node is a symlink.
    inputs.push(fs::canonicalize(node)?);
    let version = Command::new(node).arg("--version").output()?;
    if !version.status.success() {
        return Err(io::Error::other("Could not get Node.js version"));
    }
    let files = cache::input_digest(&inputs)?;
    let options = env::var_os("NODE_OPTIONS").unwrap_or_default();
    let search = env::var_os("NODE_PATH").unwrap_or_default();
    Ok((
        cache::digest(&[
            files.as_bytes(),
            &version.stdout,
            options.as_encoded_bytes(),
            search.as_encoded_bytes(),
        ]),
        inputs,
    ))
}

pub fn generate(source: &Source, node: &Path, converter: &Path) -> io::Result<bool> {
    cache::ensure_output(&source.path, &source.identity, |temporary| {
        let output = Command::new(node)
            .arg(converter)
            .args(&source.arguments)
            .arg("-o")
            .arg(temporary)
            .output()?;
        if !output.status.success() {
            return Err(io::Error::other(format!(
                "lv_font_conv failed for {}: {}",
                source.name,
                String::from_utf8_lossy(&output.stderr)
            )));
        }
        Ok(())
    })
}
