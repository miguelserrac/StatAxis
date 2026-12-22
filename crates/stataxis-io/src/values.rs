//! Reads values typed or pasted by a person.

use crate::formula::civil;
use stataxis_core::i18n::Lang;

/// Text that stands for a missing value.
pub fn is_missing(s: &str) -> bool {
    matches!(s.trim().to_lowercase().as_str(), "" | "na" | "n/a" | "nan" | "null" | "?" | "." | "-" | "#n/a" | "#n/d" | "#\u{a1}div/0!" | "#div/0!" | "#\u{a1}valor!" | "#value!")
}

/// Accepts `1234.5`, `1.234,5` and `1,234.5`, with optional currency or
/// percent signs. A single mark followed by groups of three digits is the
/// thousands mark of the language: `12.345` in Spanish, `12,345` in English.
pub fn parse_number(s: &str, lang: Lang) -> Option<f64> {
    let t: String = s.chars().filter(|c| !c.is_whitespace() && !"€$£%\u{a0}\u{202f}".contains(*c)).map(|c| if c == '\u{2212}' { '-' } else { c }).collect();
    if !t.contains(|c: char| c.is_ascii_digit()) || t.contains(|c: char| c.is_alphabetic() && !matches!(c, 'e' | 'E')) {
        return None;
    }
    let t = match (t.rfind('.'), t.rfind(',')) {
        (Some(d), Some(c)) if c > d => t.replace('.', "").replace(',', "."),
        (Some(_), Some(_)) => t.replace(',', ""),
        (Some(_), None) if grouped(&t, '.') && (lang == Lang::Es || t.matches('.').count() > 1) => t.replace('.', ""),
        (None, Some(_)) if grouped(&t, ',') && (lang == Lang::En || t.matches(',').count() > 1) => t.replace(',', ""),
        (None, Some(_)) => t.replace(',', "."),
        _ => t,
    };
    t.parse().ok().filter(|v: &f64| v.is_finite())
}

/// `1.234.567`: one to three digits, without a leading zero, and then groups of three.
fn grouped(t: &str, mark: char) -> bool {
    let mut parts = t.trim_start_matches(['-', '+']).split(mark);
    let first = parts.next().unwrap_or("");
    (1..=3).contains(&first.len()) && !first.starts_with('0') && first.bytes().all(|b| b.is_ascii_digit()) && parts.all(|p| p.len() == 3 && p.bytes().all(|b| b.is_ascii_digit()))
}

/// Numbers of one column. If any of them can only be read with a decimal
/// point, a point is a decimal mark in all of them.
pub fn parse_numbers(cells: &[Option<&str>], lang: Lang) -> Vec<Option<f64>> {
    let has = |mark: char| cells.iter().flatten().any(|s| s.matches(mark).count() == 1 && !s.contains(if mark == '.' { ',' } else { '.' }) && !grouped(s.trim(), mark));
    let lang = match (has('.'), has(',')) {
        (true, false) => Lang::En,
        (false, true) => Lang::Es,
        _ => lang,
    };
    cells.iter().map(|s| s.and_then(|s| parse_number(s, lang))).collect()
}

/// `AAAA-MM-DD` or `DD/MM/AAAA`, with an optional time, in epoch milliseconds.
pub fn parse_date(s: &str) -> Option<i64> {
    let mut words = s.trim().split([' ', 'T']);
    let parts: Vec<&str> = words.next()?.split(['-', '/', '.']).collect();
    let [a, b, c] = parts[..] else { return None };
    let (y, m, d) = if a.len() == 4 { (a, b, c) } else { (c, b, a) };
    let (mut y, m, d): (i64, i64, i64) = (y.parse().ok()?, m.parse().ok()?, d.parse().ok()?);
    if c.len() == 2 && a.len() <= 2 {
        y += if y < 50 { 2000 } else { 1900 };
    }
    let day = civil(y, m, d)?;
    let Some(time) = words.next() else { return Some(day) };
    let mut p = time.trim_end_matches('Z').split(':');
    let (h, min) = (p.next()?.parse::<i64>().ok()?, p.next()?.parse::<i64>().ok()?);
    let sec = p.next().map_or(Some(0.0), |x| x.parse::<f64>().ok())?;
    ((0..24).contains(&h) && (0..60).contains(&min) && (0.0..60.0).contains(&sec)).then(|| day + (h * 60 + min) * 60_000 + (sec * 1000.0) as i64)
}

pub fn parse_boolean(s: &str) -> Option<bool> {
    match s.trim().to_lowercase().as_str() {
        "s\u{ed}" | "si" | "yes" | "true" | "verdadero" | "1" | "x" => Some(true),
        "no" | "false" | "falso" | "0" => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_follow_the_language_only_when_ambiguous() {
        for (s, es, en) in [("12.345", 12345.0, 12.345), ("12,345", 12.345, 12345.0), ("0.345", 0.345, 0.345), ("1.234,5", 1234.5, 1234.5), ("1,234.5", 1234.5, 1234.5), ("1.234.567", 1_234_567.0, 1_234_567.0), ("-3,5 %", -3.5, -3.5), ("1e-3", 0.001, 0.001), ("2.50 €", 2.5, 2.5)] {
            assert_eq!((parse_number(s, Lang::Es), parse_number(s, Lang::En)), (Some(es), Some(en)), "{s}");
        }
        for s in ["", "abc", "1-2", "12a", "1.2.3", "e"] {
            assert_eq!(parse_number(s, Lang::Es), None, "{s}");
        }
    }

    #[test]
    fn the_column_settles_the_decimal_mark() {
        assert_eq!(parse_numbers(&[Some("1.234"), Some("2.5"), None], Lang::Es), [Some(1.234), Some(2.5), None]);
        assert_eq!(parse_numbers(&[Some("1.234"), Some("12.500")], Lang::Es), [Some(1234.0), Some(12500.0)]);
        assert_eq!(parse_numbers(&[Some("1,234"), Some("2,5")], Lang::En), [Some(1.234), Some(2.5)]);
    }

    #[test]
    fn dates_and_booleans() {
        assert_eq!(parse_date("31/12/2024"), parse_date("2024-12-31"));
        assert_eq!(parse_date("1/2/24"), parse_date("2024-02-01"));
        assert_eq!(parse_date("31/02/2024"), None);
        assert_eq!(parse_date("2024-01-01 06:30").unwrap() - parse_date("2024-01-01").unwrap(), 23_400_000);
        assert_eq!((parse_boolean("Sí"), parse_boolean("no"), parse_boolean("quizá")), (Some(true), Some(false), None));
        assert!(is_missing(" NA ") && !is_missing("0"));
    }
}
