//! Compiles the Slint UI and bundles the translations.
//!
//! Every language is one gettext file, `lang/<code>/LC_MESSAGES/lyra.po`
//! (see `lang/README.md`). The same files serve both halves of the app:
//! Slint bundles them for `@tr()` in the `.slint` files, and this script turns
//! them into a table for the `tr!` macros in Rust (`src/gui/i18n.rs`).

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::{env, fs};

const LANG_DIR: &str = "lang";
const DOMAIN: &str = "lyra";

fn main() {
    println!("cargo:rerun-if-changed={LANG_DIR}");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        windows_resources();
    }

    let catalogs = po_files();
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("cargo sets OUT_DIR"));
    fs::write(out.join("translations.rs"), rust_table(&catalogs)).expect("failed to write the translation table");

    // Strings without an explicit context share one entry between Slint and
    // Rust, rather than one per component.
    let mut config =
        slint_build::CompilerConfiguration::new().with_default_translation_context(slint_build::DefaultTranslationContext::None);
    // Slint refuses an empty translations folder, and English needs no file.
    if !catalogs.is_empty() {
        config = config.with_bundled_translations(LANG_DIR);
    }
    slint_build::compile_with_config("ui/app.slint", config).expect("failed to compile Slint UI");
}

/// The executable's icon and name in Explorer. The icon is rendered from
/// `assets/lyra_win_lin.svg` with `examples/render_icon.rs`.
fn windows_resources() {
    const ICON: &str = "assets/lyra_win_lin.ico";
    println!("cargo:rerun-if-changed={ICON}");
    let mut res = winresource::WindowsResource::new();
    res.set_icon(ICON).set("ProductName", "Lyra").set("FileDescription", "Lyra");
    res.compile().expect("couldn't add the icon to the Windows executable");
}

/// `(language code, path)` for every language, sorted by code.
fn po_files() -> Vec<(String, PathBuf)> {
    let Ok(dirs) = fs::read_dir(LANG_DIR) else { return Vec::new() };
    let mut found: Vec<(String, PathBuf)> = dirs
        .filter_map(Result::ok)
        .map(|d| (d.file_name().to_string_lossy().into_owned(), d.path().join("LC_MESSAGES").join(format!("{DOMAIN}.po"))))
        .filter(|(_, path)| path.is_file())
        .collect();
    found.sort();
    found
}

/// Generates `static CATALOGS: &[Catalog]`, each with its entries sorted by
/// (context, original) for binary search.
fn rust_table(catalogs: &[(String, PathBuf)]) -> String {
    let mut s = String::from("pub static CATALOGS: &[Catalog] = &[\n");
    for (code, path) in catalogs {
        let po = rspolib::pofile(path.to_str().expect("UTF-8 path"))
            .unwrap_or_else(|e| panic!("couldn't parse {}: {e}", path.display()));
        let name = po.metadata.get("X-Language-Name").map_or(code.as_str(), |n| n.trim());
        let plural = plural_rule(&po.metadata, path);
        // Whether a person has checked the translation; machine translations
        // say no until someone does.
        // Whether Instrument Serif (Latin and Latin Extended) can write every
        // translation; if not, the app uses the system font for headings.
        let latin = |s: &str| s.chars().all(|c| (c as u32) < 0x250 || ('\u{2000}'..='\u{21FF}').contains(&c));
        let serif = po.entries.iter().all(|e| {
            e.msgstr.as_deref().is_none_or(latin) && e.msgstr_plural.iter().all(|f| latin(f))
        });
        let checked = match po.metadata.get("X-Translation-Checked").map(|v| v.trim()) {
            Some("yes") => true,
            Some("no") | None => false,
            Some(other) => panic!("{}: X-Translation-Checked must be yes or no, not {other:?}", path.display()),
        };

        let total = po.entries.iter().filter(|e| !e.obsolete && !e.msgid.is_empty()).count();
        let mut entries: Vec<(String, String, Vec<String>)> = po
            .entries
            .iter()
            .filter(|e| !e.obsolete && !e.fuzzy() && !e.msgid.is_empty())
            .filter_map(|e| {
                let forms = if e.msgid_plural.is_some() {
                    e.msgstr_plural.clone()
                } else {
                    e.msgstr.clone().into_iter().collect()
                };
                // Untranslated entries fall back to English at runtime.
                if forms.is_empty() || forms.iter().any(String::is_empty) {
                    return None;
                }
                Some((e.msgctxt.clone().unwrap_or_default(), e.msgid.clone(), forms))
            })
            .collect();
        entries.sort();
        entries.dedup_by(|a, b| a.0 == b.0 && a.1 == b.1);

        let percent = (entries.len() * 100).checked_div(total).unwrap_or(100);
        writeln!(s, "    Catalog {{ code: {code:?}, name: {name:?}, plural: {plural:?}, percent: {percent}, checked: {checked}, serif: {serif}, entries: &[").unwrap();
        for (ctx, id, forms) in entries {
            writeln!(s, "        ({ctx:?}, {id:?}, &{forms:?}),").unwrap();
        }
        s.push_str("    ] },\n");
    }
    s.push_str("];\n");
    s
}

/// The `plural=` expression from the `Plural-Forms` header.
fn plural_rule(metadata: &std::collections::HashMap<String, String>, path: &Path) -> String {
    let Some(header) = metadata.get("Plural-Forms") else { return "n != 1".into() };
    header
        .split(';')
        .find_map(|part| part.trim().strip_prefix("plural=").map(|e| e.trim().to_string()))
        .unwrap_or_else(|| panic!("{}: Plural-Forms has no plural= expression", path.display()))
}
