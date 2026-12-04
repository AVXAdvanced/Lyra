//! Translations for text made in Rust.
//!
//! The `.slint` files translate with `@tr()`; Rust uses the macros here. Both
//! read the same gettext files in `lang/` (compiled in by `build.rs`), so a
//! language is one `.po` file and switches everywhere at once. English is the
//! source language and needs no file.
//!
//! Placeholders follow Slint: `{}` takes the next argument, `{0}` `{1}`… a
//! numbered one, `{n}` the count in plurals, and `{{` `}}` are literal braces.
//!
//! ```ignore
//! tr!("Decrypt {}", name)
//! trn!("{n} item", "{n} items", count)
//! trc!("month", "May")
//! ```

use std::fmt::Display;
use std::sync::atomic::{AtomicUsize, Ordering};

/// One bundled language.
pub struct Catalog {
    /// The folder name in `lang/`, e.g. `de` or `pt_BR`.
    pub code: &'static str,
    /// The language's own name for itself, from the `X-Language-Name` header.
    pub name: &'static str,
    /// The `plural=` expression from the `Plural-Forms` header.
    plural: &'static str,
    /// How much of the template is translated, 0 to 100.
    percent: u8,
    /// Whether a person has checked the translation, from the
    /// `X-Translation-Checked` header. Unchecked ones are machine-made.
    checked: bool,
    /// Whether Lyra's serif font has every letter the translation uses.
    serif: bool,
    /// `(context, original, translations)`, sorted by context and original.
    entries: &'static [(&'static str, &'static str, &'static [&'static str])],
}

include!(concat!(env!("OUT_DIR"), "/translations.rs"));

/// English, the source language: always available, no catalog.
pub const ENGLISH: &str = "en";
pub const ENGLISH_NAME: &str = "English";

/// 0 is English; otherwise one more than an index into `CATALOGS`.
static CURRENT: AtomicUsize = AtomicUsize::new(0);

/// Every language Lyra can show, English first: `(code, name)`.
pub fn languages() -> Vec<(&'static str, &'static str)> {
    std::iter::once((ENGLISH, ENGLISH_NAME)).chain(CATALOGS.iter().map(|c| (c.code, c.name))).collect()
}

/// The language a setting means: a code that's bundled, or the system's
/// language when it's empty. Falls back to English.
pub fn resolve(setting: &str) -> &'static str {
    if setting.is_empty() { system_language() } else { best_match(setting) }.unwrap_or(ENGLISH)
}

/// The bundled language closest to a locale such as `de-AT` or `pt_BR`.
fn best_match(locale: &str) -> Option<&'static str> {
    let norm = |s: &str| s.replace('-', "_").to_lowercase();
    let base = |s: &str| norm(s).split(['_', '@', '.']).next().unwrap_or_default().to_string();
    let wanted = norm(locale);
    let codes = || languages().into_iter().map(|(code, _)| code);
    codes().find(|c| norm(c) == wanted).or_else(|| codes().find(|c| base(c) == base(&wanted)))
}

/// The bundled language that matches the system's, if there is one.
pub fn system_language() -> Option<&'static str> {
    best_match(&sys_locale::get_locale()?)
}

/// How complete a translation is, in percent; `None` for English.
pub fn progress(code: &str) -> Option<u8> {
    CATALOGS.iter().find(|c| c.code == code).map(|c| c.percent)
}

/// Whether a person has checked a language: English, the original, always
/// counts as checked.
pub fn checked(code: &str) -> bool {
    CATALOGS.iter().find(|c| c.code == code).is_none_or(|c| c.checked)
}

/// Whether Lyra's serif font can write the language currently shown.
pub fn serif_covers_current() -> bool {
    catalog().is_none_or(|c| c.serif)
}

/// The language currently shown.
pub fn current() -> &'static str {
    match CURRENT.load(Ordering::Relaxed) {
        0 => ENGLISH,
        i => CATALOGS[i - 1].code,
    }
}

/// The name of a language, in that language.
pub fn name_of(code: &str) -> &'static str {
    languages().into_iter().find(|(c, _)| *c == code).map_or(ENGLISH_NAME, |(_, n)| n)
}

/// Switches both Rust's and Slint's translations. Text already set from
/// Rust has to be set again; Slint's own updates by itself.
pub fn select(code: &str) {
    let index = CATALOGS.iter().position(|c| c.code == code).map_or(0, |i| i + 1);
    CURRENT.store(index, Ordering::Relaxed);
    // Only fails when no translations are bundled, i.e. English only.
    let _ = slint::select_bundled_translation(if index == 0 { "" } else { code });
}

fn catalog() -> Option<&'static Catalog> {
    CURRENT.load(Ordering::Relaxed).checked_sub(1).map(|i| &CATALOGS[i])
}

fn lookup(context: &str, original: &str) -> Option<&'static [&'static str]> {
    let entries = catalog()?.entries;
    entries.binary_search_by(|(c, o, _)| (*c, *o).cmp(&(context, original))).ok().map(|i| entries[i].2)
}

/// The translation of `original`, or `original` itself.
pub fn translate<'a>(context: &str, original: &'a str) -> &'a str {
    lookup(context, original).and_then(|forms| forms.first().copied()).unwrap_or(original)
}

/// The singular or plural (or any other form the language has) for `n`.
pub fn translate_plural<'a>(context: &str, one: &'a str, many: &'a str, n: i64) -> &'a str {
    if let (Some(forms), Some(cat)) = (lookup(context, one), catalog()) {
        let i = plural::evaluate(cat.plural, n).unwrap_or(if n == 1 { 0 } else { 1 });
        if let Some(form) = forms.get(i as usize).or(forms.last()) {
            return form;
        }
    }
    if n == 1 { one } else { many }
}

/// Fills in `{}`, `{0}`… and `{n}` placeholders.
pub fn format(template: &str, args: &[&dyn Display], n: Option<i64>) -> String {
    let mut out = String::with_capacity(template.len() + 16);
    let mut next = 0;
    let mut rest = template;
    while let Some(i) = rest.find(['{', '}']) {
        out.push_str(&rest[..i]);
        let tail = &rest[i..];
        if tail.starts_with("{{") || tail.starts_with("}}") {
            out.push_str(&tail[..1]);
            rest = &tail[2..];
            continue;
        }
        let close = if tail.starts_with('{') { tail.find('}') } else { None };
        let Some(close) = close else {
            out.push_str(&tail[..1]);
            rest = &tail[1..];
            continue;
        };
        let name = &tail[1..close];
        let arg = match name {
            "" => {
                next += 1;
                args.get(next - 1).map(|a| a.to_string())
            }
            "n" => n.map(|n| n.to_string()),
            _ => name.parse::<usize>().ok().and_then(|k| args.get(k)).map(|a| a.to_string()),
        };
        match arg {
            Some(a) => out.push_str(&a),
            None => out.push_str(&tail[..=close]),
        }
        rest = &tail[close + 1..];
    }
    out.push_str(rest);
    out
}

/// Translates a string literal, filling in any arguments.
macro_rules! tr {
    ($text:literal $(,)?) => {
        $crate::gui::i18n::format($crate::gui::i18n::translate("", $text), &[], None)
    };
    ($text:literal, $($arg:expr),+ $(,)?) => {
        $crate::gui::i18n::format($crate::gui::i18n::translate("", $text), &[$(&$arg),+], None)
    };
}

/// Like `tr!`, with a context that tells apart identical English words,
/// e.g. `trc!("month", "May")`.
macro_rules! trc {
    ($ctx:literal, $text:literal $(,)?) => {
        $crate::gui::i18n::format($crate::gui::i18n::translate($ctx, $text), &[], None)
    };
    ($ctx:literal, $text:literal, $($arg:expr),+ $(,)?) => {
        $crate::gui::i18n::format($crate::gui::i18n::translate($ctx, $text), &[$(&$arg),+], None)
    };
}

/// The form for a count: `trn!("{n} file", "{n} files", count)`. Further
/// arguments fill `{}` / `{0}`… as in `tr!`.
macro_rules! trn {
    ($one:literal, $many:literal, $n:expr $(,)?) => {{
        let n = $n as i64;
        $crate::gui::i18n::format($crate::gui::i18n::translate_plural("", $one, $many, n), &[], Some(n))
    }};
    ($one:literal, $many:literal, $n:expr, $($arg:expr),+ $(,)?) => {{
        let n = $n as i64;
        $crate::gui::i18n::format($crate::gui::i18n::translate_plural("", $one, $many, n), &[$(&$arg),+], Some(n))
    }};
}

pub(crate) use {tr, trc, trn};

/// Evaluates gettext `plural=` expressions, the C-like formulas in
/// `Plural-Forms` headers such as `(n%10==1 && n%100!=11 ? 0 : 1)`.
mod plural {
    pub fn evaluate(expr: &str, n: i64) -> Option<i64> {
        let tokens = tokenize(expr)?;
        let mut p = Parser { tokens: &tokens, pos: 0, n };
        let v = p.ternary()?;
        (p.pos == tokens.len()).then_some(v)
    }

    #[derive(Clone, Copy, PartialEq, Debug)]
    enum Tok {
        Num(i64),
        N,
        Op(&'static str),
    }

    const OPS: [&str; 18] =
        ["||", "&&", "==", "!=", "<=", ">=", "<", ">", "+", "-", "*", "/", "%", "!", "?", ":", "(", ")"];

    fn tokenize(s: &str) -> Option<Vec<Tok>> {
        let mut out = Vec::new();
        let mut rest = s.trim_end_matches(';');
        loop {
            rest = rest.trim_start();
            let Some(c) = rest.chars().next() else { return Some(out) };
            if c.is_ascii_digit() {
                let len = rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len());
                out.push(Tok::Num(rest[..len].parse().ok()?));
                rest = &rest[len..];
            } else if c == 'n' {
                out.push(Tok::N);
                rest = &rest[1..];
            } else {
                let op = OPS.iter().find(|op| rest.starts_with(**op))?;
                out.push(Tok::Op(op));
                rest = &rest[op.len()..];
            }
        }
    }

    struct Parser<'a> {
        tokens: &'a [Tok],
        pos: usize,
        n: i64,
    }

    impl Parser<'_> {
        fn eat(&mut self, op: &str) -> bool {
            let hit = matches!(self.tokens.get(self.pos), Some(Tok::Op(o)) if *o == op);
            if hit {
                self.pos += 1;
            }
            hit
        }

        fn ternary(&mut self) -> Option<i64> {
            let cond = self.binary(0)?;
            if !self.eat("?") {
                return Some(cond);
            }
            let yes = self.ternary()?;
            self.eat(":").then_some(())?;
            let no = self.ternary()?;
            Some(if cond != 0 { yes } else { no })
        }

        /// Precedence climbing over the binary operators, loosest first.
        fn binary(&mut self, level: usize) -> Option<i64> {
            const LEVELS: [&[&str]; 6] = [&["||"], &["&&"], &["==", "!="], &["<=", ">=", "<", ">"], &["+", "-"], &["*", "/", "%"]];
            if level == LEVELS.len() {
                return self.unary();
            }
            let mut left = self.binary(level + 1)?;
            'outer: loop {
                for op in LEVELS[level] {
                    if self.eat(op) {
                        let right = self.binary(level + 1)?;
                        left = match *op {
                            "||" => (left != 0 || right != 0) as i64,
                            "&&" => (left != 0 && right != 0) as i64,
                            "==" => (left == right) as i64,
                            "!=" => (left != right) as i64,
                            "<=" => (left <= right) as i64,
                            ">=" => (left >= right) as i64,
                            "<" => (left < right) as i64,
                            ">" => (left > right) as i64,
                            "+" => left.checked_add(right)?,
                            "-" => left.checked_sub(right)?,
                            "*" => left.checked_mul(right)?,
                            "/" => left.checked_div(right)?,
                            _ => left.checked_rem(right)?,
                        };
                        continue 'outer;
                    }
                }
                return Some(left);
            }
        }

        fn unary(&mut self) -> Option<i64> {
            if self.eat("!") {
                return Some((self.unary()? == 0) as i64);
            }
            if self.eat("(") {
                let v = self.ternary()?;
                return self.eat(")").then_some(v);
            }
            let tok = *self.tokens.get(self.pos)?;
            self.pos += 1;
            match tok {
                Tok::Num(v) => Some(v),
                Tok::N => Some(self.n),
                Tok::Op(_) => None,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Russian's three forms: 1, 21… / 2–4, 22… / 5–20, 0, 11–14…
    #[test]
    fn russian_plural_rule() {
        let rule = "(n%10==1 && n%100!=11 ? 0 : n%10>=2 && n%10<=4 && (n%100<10 || n%100>=20) ? 1 : 2)";
        let forms: Vec<i64> = [1, 2, 4, 5, 11, 12, 14, 21, 22, 25, 0, 111].iter().map(|&n| plural::evaluate(rule, n).unwrap()).collect();
        assert_eq!(forms, [0, 1, 1, 2, 2, 2, 2, 0, 1, 2, 2, 2]);
    }

    /// Languages.md and lang/ agree: every bundled language is listed as
    /// Included with its native name and the right Checked mark, and nothing
    /// is listed as Included without being bundled.
    #[test]
    fn languages_md_matches_lang_folder() {
        let md = include_str!("../../Languages.md");
        let mut rows = Vec::new();
        for line in md.lines().filter(|l| l.starts_with("| ") && l.contains("| `")) {
            let cells: Vec<&str> = line.trim_matches('|').split('|').map(str::trim).collect();
            let [english, native, code, status, checked, _notes] = cells[..] else {
                panic!("Languages.md: a row needs 6 columns: {line}");
            };
            rows.push((english, native, code.trim_matches('`'), status, checked));
        }
        assert!(rows.windows(2).all(|w| w[0].0 < w[1].0), "Languages.md isn't in alphabetical order");

        for &(english, native, code, status, checked) in &rows {
            let included = status == "Included";
            assert!(included || status == "—", "Languages.md: {english}: status must be Included or —, not {status:?}");
            if code == ENGLISH {
                assert!(included && checked == "Original", "Languages.md: English must be Included and Original");
                continue;
            }
            match CATALOGS.iter().find(|c| c.code == code) {
                None => assert!(!included, "Languages.md lists {english} as Included, but there's no lang/{code}/LC_MESSAGES/lyra.po"),
                Some(c) => {
                    assert!(included, "lang/{code} exists, but Languages.md doesn't list {english} as Included");
                    assert_eq!(c.name, native, "{english}: X-Language-Name in lang/{code} and the native name in Languages.md differ");
                    let expected = if c.checked { "✓ Checked" } else { "ⓘ AI-generated" };
                    assert_eq!(checked, expected, "{english}: Languages.md's Checked column disagrees with X-Translation-Checked in lang/{code}");
                }
            }
        }
        for c in CATALOGS {
            assert!(rows.iter().any(|r| r.2 == c.code), "lang/{} isn't listed in Languages.md", c.code);
        }
    }

    #[test]
    fn placeholders() {
        assert_eq!(format("Decrypt {}", &[&"a.lyra"], None), "Decrypt a.lyra");
        assert_eq!(format("{1} before {0}", &[&"a", &"b"], None), "b before a");
        assert_eq!(format("{n} items in {}", &[&"~/x"], Some(3)), "3 items in ~/x");
        assert_eq!(format("{{literal}} {}", &[&1], None), "{literal} 1");
        assert_eq!(format("{unknown} {", &[], None), "{unknown} {");
    }

    #[test]
    fn english_passes_through() {
        assert_eq!(tr!("Encrypt {}", "3 files"), "Encrypt 3 files");
        assert_eq!(trn!("{n} file", "{n} files", 1), "1 file");
        assert_eq!(trn!("{n} file", "{n} files", 2), "2 files");
        assert_eq!(trc!("month", "May"), "May");
    }

    #[test]
    fn plural_rules() {
        let polish = "(n==1 ? 0 : n%10>=2 && n%10<=4 && (n%100<10 || n%100>=20) ? 1 : 2)";
        let forms: Vec<i64> = [1, 2, 5, 12, 22, 25, 101].iter().map(|&n| plural::evaluate(polish, n).unwrap()).collect();
        assert_eq!(forms, [0, 1, 2, 2, 1, 2, 2]);
        assert_eq!(plural::evaluate("n != 1", 1), Some(0));
        assert_eq!(plural::evaluate("n > 1;", 0), Some(0));
        assert_eq!(plural::evaluate("0", 7), Some(0));
        assert_eq!(plural::evaluate("n %", 1), None);
    }

    #[test]
    fn locales_match_languages() {
        assert_eq!(best_match("en-GB"), Some(ENGLISH));
        assert_eq!(best_match("en_US.UTF-8"), Some(ENGLISH));
        assert_eq!(resolve("xx"), ENGLISH);
    }
}
