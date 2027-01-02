//! Compiles the Slint UI and bundles the translations.
//!
//! Every language is one gettext file, `lang/<code>/LC_MESSAGES/lyra.po`
//! (see `lang/README.md`). The same files serve both halves of the app:
//! Slint bundles them for `@tr()` in the `.slint` files, and this script turns
//! them into a table for the `tr!` macros in Rust (`src/gui/i18n.rs`).
//!
//! Also passes on the switches in `flags.toml`, and records what the build is
//! made of, for `src/gui/build_info.rs`.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs};

const LANG_DIR: &str = "lang";
const DOMAIN: &str = "lyra";

fn main() {
    println!("cargo:rerun-if-changed={LANG_DIR}");

    let flags = Flags::read();
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        windows_resources(flags.unstable);
        // libraries only from System32, not from Lyra's own folder (src/dlls.rs)
        if env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
            println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
        }
    }

    let catalogs = po_files();
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("cargo sets OUT_DIR"));
    fs::write(out.join("translations.rs"), rust_table(&catalogs)).expect("failed to write the translation table");
    fs::write(out.join("libraries.rs"), libraries_table()).expect("failed to write the library table");
    fs::write(out.join("flags.rs"), flags.constants()).expect("failed to write the flags");
    // leaves out the code that runs cargo altogether (src/gui/dev.rs)
    println!("cargo:rustc-check-cfg=cfg(dev_options)");
    if flags.dev_options {
        println!("cargo:rustc-cfg=dev_options");
    }
    build_identity(!flags.disable_dirty);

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

/// The switches in `flags.toml`.
struct Flags {
    updates: bool,
    auto_updates: bool,
    allow_prerelease: bool,
    unstable: bool,
    dev_options: bool,
    disable_dirty: bool,
}

impl Flags {
    /// Strict, because the scripts look for the very same lines: anything
    /// else stops the build rather than being taken for `false`.
    fn read() -> Self {
        const FILE: &str = "flags.toml";
        println!("cargo:rerun-if-changed={FILE}");
        let text = fs::read_to_string(FILE).unwrap_or_else(|e| panic!("failed to read {FILE}: {e}"));
        let (mut updates, mut auto_updates, mut allow_prerelease) = (None, None, None);
        let (mut unstable, mut dev_options, mut disable_dirty, mut hardened) = (None, None, None, None);
        // comments may follow a flag; [headings] are only for reading
        let lines = text.lines().map(|l| l.split('#').next().unwrap_or_default().trim_end());
        for line in lines.filter(|l| !l.is_empty() && !l.starts_with('[')) {
            let (name, value) = match line.split_once(" = ") {
                Some((name, "true")) => (name, true),
                Some((name, "false")) => (name, false),
                _ => panic!("{FILE}: expected `name = true` or `name = false`, not `{line}`"),
            };
            let flag = match name {
                "updates" => &mut updates,
                "auto_updates" => &mut auto_updates,
                "allow_prerelease" => &mut allow_prerelease,
                "unstable" => &mut unstable,
                "dev_options" => &mut dev_options,
                "disable_dirty" => &mut disable_dirty,
                "hardened" => &mut hardened,
                _ => panic!("{FILE}: there is no flag called `{name}`"),
            };
            assert!(flag.replace(value).is_none(), "{FILE}: `{name}` is there twice");
        }
        let set = |flag: Option<bool>, name| flag.unwrap_or_else(|| panic!("{FILE}: `{name}` is missing"));
        // only for scripts/macos-bundle.sh, which signs the app; checked here
        // so a typo doesn't quietly turn it off
        set(hardened, "hardened");
        Self {
            updates: set(updates, "updates"),
            auto_updates: set(auto_updates, "auto_updates"),
            allow_prerelease: set(allow_prerelease, "allow_prerelease"),
            unstable: set(unstable, "unstable"),
            dev_options: set(dev_options, "dev_options"),
            disable_dirty: set(disable_dirty, "disable_dirty"),
        }
    }

    fn constants(&self) -> String {
        format!(
            "/// Lyra looks for new versions and can install them.\npub const UPDATES: bool = {};\n\
             /// Lyra may look for them without being asked.\npub const AUTO_UPDATES: bool = {};\n\
             /// Pre-releases can be included.\npub const ALLOW_PRERELEASE: bool = {};\n\
             /// An unstable build, with the orange logo and icons.\npub const UNSTABLE: bool = {};\n\
             /// Development options can be turned on.\npub const DEV_OPTIONS: bool = {};\n",
            self.updates, self.auto_updates, self.allow_prerelease, self.unstable, self.dev_options
        )
    }
}

/// The executable's icon and name in Explorer. The icon is rendered from
/// `assets/lyra_win_lin.svg` with `examples/render_icon.rs`.
fn windows_resources(unstable: bool) {
    let icon = if unstable { "assets/lyra_win_lin_unstable.ico" } else { "assets/lyra_win_lin.ico" };
    println!("cargo:rerun-if-changed={icon}");
    // Built with Zig (scripts/release.sh, on any system): its own resource
    // compiler does it, so nothing else has to be installed.
    if env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("gnu") && zig_resources(icon) {
        return;
    }
    let mut res = winresource::WindowsResource::new();
    res.set_icon(icon).set("ProductName", "Lyra").set("FileDescription", "Lyra");
    res.compile().expect("couldn't add the icon to the Windows executable");
}

/// The same resources through `zig rc`. False if there's no Zig.
fn zig_resources(icon: &str) -> bool {
    println!("cargo:rerun-if-env-changed=CARGO_ZIGBUILD_ZIG_PATH");
    let zig = env::var_os("CARGO_ZIGBUILD_ZIG_PATH").unwrap_or_else(|| "zig".into());
    if output(Command::new(&zig).arg("version")).is_none() {
        return false;
    }
    let part = |name: &str| env::var(format!("CARGO_PKG_VERSION_{name}")).expect("cargo sets the version");
    let numbers = format!("{},{},{},0", part("MAJOR"), part("MINOR"), part("PATCH"));
    let version = env::var("CARGO_PKG_VERSION").expect("cargo sets the version");
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("cargo sets OUT_DIR"));
    let icon = env::current_dir().expect("there's a current folder").join(icon);
    let icon = icon.to_str().expect("UTF-8 path").replace('\\', "\\\\");
    // 0x40004: a Windows program; 1: an application; 0x0409, 1200: English, Unicode
    let script = format!(
        r#"// made by build.rs
#pragma code_page(65001)
1 ICON "{icon}"
1 VERSIONINFO
FILEVERSION {numbers}
PRODUCTVERSION {numbers}
FILEOS 0x40004
FILETYPE 1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904b0"
    BEGIN
      VALUE "ProductName", "Lyra"
      VALUE "FileDescription", "Lyra"
      VALUE "FileVersion", "{version}"
      VALUE "ProductVersion", "{version}"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x0409, 1200
  END
END
"#
    );
    let (rc, object) = (out.join("lyra.rc"), out.join("lyra-resources.o"));
    fs::write(&rc, script).expect("failed to write the resource script");
    let arch = match env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("aarch64") => "arm64",
        Ok("x86") => "x86",
        _ => "x64",
    };
    let status = Command::new(&zig)
        .args(["rc", "/:output-format", "coff", "/:target", arch, "--"])
        .args([&rc, &object])
        .status();
    assert!(status.is_ok_and(|s| s.success()), "zig couldn't make the icon of the Windows executable");
    println!("cargo:rustc-link-arg-bins={}", object.display());
    true
}

/// Passes on the commit and the compiler. Without Git, or outside Lyra's own
/// repository (a source archive), the commit stays empty.
fn build_identity(mark_dirty: bool) {
    // what a build is made from; other files can't make it differ
    const INPUTS: &[&str] = &["src", "ui", "lang", "assets", "build.rs", "flags.toml", "Cargo.toml", "Cargo.lock"];

    let mut commit = String::new();
    let mut date = String::new();
    // an archive unpacked inside some other repository isn't tracked there
    if git(&["ls-files", "--error-unmatch", "Cargo.toml"]).is_some()
        && let Some(head) = git(&["log", "-1", "--format=%h %cs"])
        && let Some((hash, day)) = head.split_once(' ')
    {
        commit = hash.into();
        date = day.into();
        // grows with every commit and checkout
        if let Some(log) = git(&["rev-parse", "--git-path", "logs/HEAD"]).filter(|p| Path::new(p).exists()) {
            println!("cargo:rerun-if-changed={log}");
        }
        // Only for release builds: keeping it right means running this script,
        // and with it the Slint compiler, after every change to the source.
        if mark_dirty && env::var("PROFILE").as_deref() == Ok("release") {
            for input in INPUTS {
                println!("cargo:rerun-if-changed={input}");
            }
            let mut status = vec!["--no-optional-locks", "status", "--porcelain", "--"];
            status.extend(INPUTS);
            if git(&status).is_none_or(|changes| !changes.is_empty()) {
                commit.push_str("-dirty");
            }
        }
    }
    println!("cargo:rustc-env=LYRA_COMMIT={commit}");
    println!("cargo:rustc-env=LYRA_COMMIT_DATE={date}");

    // "rustc 1.92.0 (ded5c06cf 2025-12-08)"
    let rustc = env::var_os("RUSTC").and_then(|rustc| output(Command::new(rustc).arg("--version"))).unwrap_or_default();
    println!("cargo:rustc-env=LYRA_RUSTC={}", rustc.split(' ').nth(1).unwrap_or("unknown"));
}

fn git(args: &[&str]) -> Option<String> {
    output(Command::new("git").args(args))
}

/// What a command printed, or `None` if it's missing or failed.
fn output(command: &mut Command) -> Option<String> {
    let out = command.output().ok().filter(|out| out.status.success())?;
    Some(String::from_utf8(out.stdout).ok()?.trim().to_string())
}

/// Generates `static LIBRARIES`: the name and exact version of everything in
/// Cargo.toml that ends up in the app.
fn libraries_table() -> String {
    println!("cargo:rerun-if-changed=Cargo.toml");
    println!("cargo:rerun-if-changed=Cargo.lock");
    let manifest = fs::read_to_string("Cargo.toml").expect("failed to read Cargo.toml");
    let lock = fs::read_to_string("Cargo.lock").expect("failed to read Cargo.lock");
    let os = format!("\"{}\"", env::var("CARGO_CFG_TARGET_OS").expect("cargo sets the target"));

    // `(name, version, the rest)` of every package in the lock file
    let packages: Vec<(&str, &str, &str)> = lock
        .split("[[package]]")
        .filter_map(|package| {
            let field = |key: &str| package.lines().find_map(|l| l.strip_prefix(key)?.strip_prefix(" = \"")?.strip_suffix('"'));
            Some((field("name")?, field("version")?, package))
        })
        .collect();
    let lyra = packages.iter().find(|p| p.0 == "lyra").expect("Cargo.lock lists Lyra").2;

    let mut names: Vec<&str> = Vec::new();
    let mut included = false;
    for line in manifest.lines() {
        if line.starts_with('[') {
            included = line == "[dependencies]" || (line.starts_with("[target.") && line.contains(&os) && line.ends_with(".dependencies]"));
        } else if included && !line.starts_with('#') {
            names.extend(line.split_once(" = ").map(|(name, _)| name));
        }
    }
    names.sort_unstable();

    let mut s = String::from("pub static LIBRARIES: &[(&str, &str)] = &[\n");
    for name in names {
        // the version is spelled out there if several are in use
        let version = lyra
            .lines()
            .find_map(|l| l.trim().strip_prefix('"')?.strip_prefix(name)?.strip_prefix(' ')?.strip_suffix("\","))
            .or_else(|| packages.iter().find(|p| p.0 == name).map(|p| p.1))
            .unwrap_or_else(|| panic!("{name} isn't in Cargo.lock"));
        writeln!(s, "    ({name:?}, {version:?}),").unwrap();
    }
    s.push_str("];\n");
    s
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
        // Whether Instrument Serif (Latin and Latin Extended) can write every
        // translation; if not, the app uses the system font for headings.
        let latin = |s: &str| s.chars().all(|c| (c as u32) < 0x250 || ('\u{2000}'..='\u{21FF}').contains(&c));
        let serif = po.entries.iter().all(|e| {
            e.msgstr.as_deref().is_none_or(latin) && e.msgstr_plural.iter().all(|f| latin(f))
        });
        // Whether a person has checked the translation; machine translations
        // say no until someone does.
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
