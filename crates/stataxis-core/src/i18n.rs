//! Interface language.
//!
//! The engine never decides the language of a text. [`t!`](crate::t) and
//! [`tf!`](crate::tf) wrap a Spanish template, the numbers of a sentence keep
//! their value, and the final text is written by [`render`] when it leaves the
//! engine. Stored results can therefore change language without being computed
//! again. English texts live in `locales/en.json`; the tests of this module
//! fail when one is missing.

use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::Value;
use std::borrow::Cow;
use std::cell::Cell;
use std::collections::HashMap;
use std::fmt::{Display, Write};
use std::sync::LazyLock;

/// Private-use characters that delimit a message inside a string.
const OPEN: char = '\u{E000}';
const SEP: char = '\u{E001}';
const CLOSE: char = '\u{E002}';

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Lang {
    #[default]
    Es,
    En,
}

impl Lang {
    pub fn code(self) -> &'static str {
        match self {
            Self::Es => "es",
            Self::En => "en",
        }
    }
}

/// Translatable text without variable parts.
#[macro_export]
macro_rules! t {
    ($text:literal) => {
        concat!("\u{E000}", $text, "\u{E002}")
    };
}

/// Translatable template: every `{}` takes the next argument.
#[macro_export]
macro_rules! tf {
    ($template:literal $(, $arg:expr)+ $(,)?) => {{
        const _: () = assert!(
            $crate::i18n::slots($template) == [$(stringify!($arg)),+].len(),
            "the number of arguments does not match the template"
        );
        $crate::i18n::encode($template, &[$(&$arg as &dyn ::std::fmt::Display),+])
    }};
}

/// Number of `{}` in a template.
pub const fn slots(template: &str) -> usize {
    let b = template.as_bytes();
    let (mut i, mut n) = (0, 0);
    while i + 1 < b.len() {
        if b[i] == b'{' && b[i + 1] == b'}' {
            n += 1;
            i += 1;
        }
        i += 1;
    }
    n
}

#[doc(hidden)]
pub fn encode(template: &str, args: &[&dyn Display]) -> String {
    let mut out = String::with_capacity(template.len() + 16 * args.len());
    out.push(OPEN);
    out.push_str(template);
    for a in args {
        out.push(SEP);
        let _ = write!(out, "{a}");
    }
    out.push(CLOSE);
    out
}

/// Number whose separators depend on the language.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Number {
    Fixed(usize),
    Scientific,
    Percent(usize),
}

pub(crate) fn encode_number(value: f64, style: Number) -> String {
    let style = match style {
        Number::Fixed(d) => format!("f{d}"),
        Number::Scientific => "e".into(),
        Number::Percent(d) => format!("p{d}"),
    };
    format!("{OPEN}#{style}{SEP}{value:e}{CLOSE}")
}

static ENGLISH: LazyLock<HashMap<String, String>> =
    LazyLock::new(|| serde_json::from_str(include_str!("../locales/en.json")).expect("valid catalogue"));

fn lookup(key: &str, lang: Lang) -> &str {
    match lang {
        Lang::Es => key,
        Lang::En => ENGLISH.get(key).map_or(key, String::as_str),
    }
}

/// Writes every message of a text in the given language.
pub fn render(text: &str, lang: Lang) -> Cow<'_, str> {
    if !text.contains([OPEN, SEP, CLOSE]) {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    expand(text, lang, &mut out);
    Cow::Owned(out)
}

fn expand(text: &str, lang: Lang, out: &mut String) {
    let mut rest = text;
    while let Some(at) = rest.find([OPEN, SEP, CLOSE]) {
        out.push_str(&rest[..at]);
        let marker = OPEN.len_utf8();
        let body = &rest[at + marker..];
        if !rest[at..].starts_with(OPEN) {
            rest = body;
            continue;
        }
        let (fields, used) = split(body);
        message(&fields, lang, out);
        rest = &body[used..];
    }
    out.push_str(rest);
}

/// Fields up to the matching close marker, and the bytes read.
fn split(body: &str) -> (Vec<&str>, usize) {
    let (mut depth, mut start, mut fields) = (0usize, 0usize, Vec::new());
    for (i, c) in body.char_indices() {
        match c {
            OPEN => depth += 1,
            SEP if depth == 0 => {
                fields.push(&body[start..i]);
                start = i + c.len_utf8();
            }
            CLOSE if depth == 0 => {
                fields.push(&body[start..i]);
                return (fields, i + c.len_utf8());
            }
            CLOSE => depth -= 1,
            _ => {}
        }
    }
    fields.push(&body[start..]);
    (fields, body.len())
}

fn message(fields: &[&str], lang: Lang, out: &mut String) {
    let key = fields[0];
    if let (Some(style), Some(value)) = (key.strip_prefix('#'), fields.get(1).and_then(|v| v.parse::<f64>().ok())) {
        out.push_str(&number(value, style, lang));
        return;
    }
    let template = lookup(key, lang);
    if fields.len() == 1 {
        out.push_str(template);
        return;
    }
    let mut parts = template.split("{}");
    out.push_str(parts.next().unwrap_or_default());
    for (part, arg) in parts.zip(&fields[1..]) {
        expand(arg, lang, out);
        out.push_str(part);
    }
}

fn number(value: f64, style: &str, lang: Lang) -> String {
    let decimals = style.get(1..).and_then(|d| d.parse().ok()).unwrap_or(0);
    match style.chars().next() {
        Some('e') => {
            let s = format!("{value:.3e}");
            if lang == Lang::Es { s.replace('.', ",") } else { s }
        }
        Some('p') => format!("{}{}", fixed(value * 100.0, decimals, lang), if lang == Lang::Es { " %" } else { "%" }),
        _ => fixed(value, decimals, lang),
    }
}

/// `1.234.567,8` in Spanish, `1,234,567.8` in English.
fn fixed(value: f64, decimals: usize, lang: Lang) -> String {
    let (group, point, from) = match lang {
        Lang::Es => ('.', ',', 5),
        Lang::En => (',', '.', 4),
    };
    let raw = format!("{:.*}", decimals, value.abs());
    let (int, frac) = raw.split_once('.').unwrap_or((&raw, ""));
    let mut out = String::with_capacity(raw.len() + 4);
    if value < 0.0 && raw.chars().any(|c| c != '0' && c != '.') {
        out.push('-');
    }
    for (i, c) in int.chars().enumerate() {
        if i > 0 && (int.len() - i) % 3 == 0 && int.len() >= from {
            out.push(group);
        }
        out.push(c);
    }
    if !frac.is_empty() {
        out.push(point);
        out.push_str(frac);
    }
    out
}

/// Writes every string of a JSON value in the given language.
pub fn render_value(value: &mut Value, lang: Lang) {
    match value {
        Value::String(s) => {
            if let Cow::Owned(new) = render(s, lang) {
                *s = new;
            }
        }
        Value::Array(a) => a.iter_mut().for_each(|v| render_value(v, lang)),
        Value::Object(o) => {
            o.values_mut().for_each(|v| render_value(v, lang));
            let coded: Vec<String> = o.keys().filter(|k| k.contains(OPEN)).cloned().collect();
            for k in coded {
                if let Some(v) = o.remove(&k) {
                    o.insert(render(&k, lang).into_owned(), v);
                }
            }
        }
        _ => {}
    }
}

/// Copy of a structure with all its texts in the given language.
pub fn render_all<T: Serialize + DeserializeOwned>(value: &T, lang: Lang) -> crate::Result<T> {
    let mut json = serde_json::to_value(value)?;
    render_value(&mut json, lang);
    Ok(serde_json::from_value(json)?)
}

thread_local! {
    static CURRENT: Cell<Lang> = const { Cell::new(Lang::Es) };
}

/// Runs a closure whose calls to [`local`] use the given language.
pub fn with<T>(lang: Lang, f: impl FnOnce() -> T) -> T {
    struct Restore(Lang);
    impl Drop for Restore {
        fn drop(&mut self) {
            CURRENT.set(self.0);
        }
    }
    let _restore = Restore(CURRENT.replace(lang));
    f()
}

pub fn current() -> Lang {
    CURRENT.get()
}

/// Text in the language of the enclosing [`with`], Spanish outside of it.
pub fn local(text: &str) -> Cow<'_, str> {
    render(text, current())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::format::{num, pct};
    use std::path::{Path, PathBuf};

    #[test]
    fn messages_nest_and_keep_their_numbers() {
        let inner = tf!("el conjunto de datos «{}»", "ventas");
        let s = format!("{} · {}", tf!("No se encontró {}.", inner), tf!("Datos: {}", num(12345.5, 1)));
        assert_eq!(render(&s, Lang::Es), "No se encontró el conjunto de datos «ventas». · Datos: 12.345,5");
        assert_eq!(render(&s, Lang::En), "Could not find the dataset “ventas”. · Data: 12,345.5");
        assert_eq!(render(t!("Media"), Lang::En), "Mean");
        assert_eq!(render(&pct(0.256, 1), Lang::En), "25.6%");
        // User data is never translated.
        assert_eq!(render("Media", Lang::En), "Media");
        assert_eq!(render("roto \u{E000}Media", Lang::Es), "roto Media");
    }

    #[test]
    fn structures_and_threads() {
        let mut v = serde_json::json!({ "a": [t!("Media"), 1], "b": { "c": "x" } });
        render_value(&mut v, Lang::En);
        assert_eq!(v, serde_json::json!({ "a": ["Mean", 1], "b": { "c": "x" } }));
        assert_eq!(with(Lang::En, || local(t!("Media")).into_owned()), "Mean");
        assert_eq!(local(t!("Media")), "Media");
    }

    fn sources(folder: &Path, out: &mut Vec<PathBuf>) {
        for e in std::fs::read_dir(folder).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                if !["target", "node_modules", "tests", "gen"].contains(&e.file_name().to_string_lossy().as_ref()) {
                    sources(&p, out);
                }
            } else if p.extension().is_some_and(|x| x == "rs") {
                out.push(p);
            }
        }
    }

    /// String literals of a source file with the text that precedes each one,
    /// leaving out comments and the test module.
    fn literals(source: &str) -> Vec<(String, String)> {
        let source = source.split("#[cfg(test)]\nmod ").next().unwrap();
        let c: Vec<char> = source.chars().collect();
        let (mut i, mut out) = (0, Vec::new());
        while i < c.len() {
            match c[i] {
                '/' if c.get(i + 1) == Some(&'/') => {
                    while i < c.len() && c[i] != '\n' {
                        i += 1;
                    }
                }
                '\'' if c.get(i + 1) == Some(&'\\') => i += c[i + 3..].iter().position(|x| *x == '\'').unwrap() + 4,
                '\'' if c.get(i + 2) == Some(&'\'') => i += 3,
                'r' if c.get(i + 1) == Some(&'"') && !c[i - 1].is_alphanumeric() => {
                    i += 2;
                    while c[i] != '"' {
                        i += 1;
                    }
                    i += 1;
                }
                'r' if c.get(i + 1) == Some(&'#') && c.get(i + 2) == Some(&'"') => {
                    i += 3;
                    while !(c[i] == '"' && c[i + 1] == '#') {
                        i += 1;
                    }
                    i += 2;
                }
                '"' => {
                    let before: String = c[i.saturating_sub(24)..i].iter().collect();
                    let mut text = String::new();
                    i += 1;
                    while c[i] != '"' {
                        if c[i] == '\\' {
                            i += 1;
                            match c[i] {
                                'n' => text.push('\n'),
                                't' => text.push('\t'),
                                'r' => text.push('\r'),
                                '\n' => {
                                    while c[i + 1].is_whitespace() {
                                        i += 1;
                                    }
                                }
                                other => text.push(other),
                            }
                        } else {
                            text.push(c[i]);
                        }
                        i += 1;
                    }
                    i += 1;
                    out.push((before, text));
                }
                _ => i += 1,
            }
        }
        out
    }

    /// Every text wrapped in `t!` or `tf!` has its English version, and texts
    /// that look Spanish are always wrapped.
    #[test]
    fn no_translation_is_missing() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let mut files = Vec::new();
        sources(&root.join("crates"), &mut files);
        sources(&root.join("apps/desktop/src-tauri/src"), &mut files);
        assert!(files.len() > 50);
        let (mut missing, mut used) = (Vec::new(), std::collections::HashSet::new());
        for f in &files {
            if f.ends_with("i18n.rs") || f.ends_with("tests.rs") {
                continue;
            }
            // Git may check the sources out with Windows line ends.
            for (before, text) in literals(&std::fs::read_to_string(f).unwrap().replace("\r\n", "\n")) {
                let before = before.trim_end();
                let name = f.file_name().unwrap().to_string_lossy();
                let wrapped = ["t!(", "tf!("].iter().any(|m| before.strip_suffix(m).is_some_and(|b| !b.ends_with(|c: char| c.is_alphanumeric() || c == '_')));
                if wrapped {
                    match ENGLISH.get(text.as_str()) {
                        None => missing.push(format!("{name}: {text}")),
                        Some(en) if slots(en) != slots(&text) => missing.push(format!("{name}: placeholders of {text}")),
                        Some(_) => {}
                    }
                    used.insert(text);
                } else if name != "datasets.rs" && text.contains(char::is_alphabetic) && text.contains(['¿', '¡', '«', 'ñ', 'á', 'é', 'í', 'ó', 'ú']) {
                    missing.push(format!("{name}: not wrapped: {text}"));
                }
            }
        }
        assert!(missing.is_empty(), "{} texts without translation:\n{}", missing.len(), missing.join("\n"));
        let unused: Vec<&String> = ENGLISH.keys().filter(|k| !used.contains(*k)).collect();
        assert!(unused.is_empty(), "translations that are no longer used: {unused:#?}");
    }
}
