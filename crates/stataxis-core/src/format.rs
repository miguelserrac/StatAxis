//! Number formatting. The separators are chosen when the text is written in a
//! language; see [`crate::i18n`].

use crate::i18n::{encode_number, Number};
use crate::{t, tf};

/// Fixed decimals with thousands grouping: `1.234,50` or `1,234.50`.
pub fn num(value: f64, decimals: usize) -> String {
    if !value.is_finite() {
        return "—".into();
    }
    encode_number(value, Number::Fixed(decimals))
}

/// Compact representation with a sensible number of significant digits.
pub fn auto(value: f64) -> String {
    let a = value.abs();
    if !value.is_finite() {
        "—".into()
    } else if a != 0.0 && !(1e-4..1e12).contains(&a) {
        encode_number(value, Number::Scientific)
    } else if value.fract() == 0.0 {
        num(value, 0)
    } else if a >= 1000.0 {
        num(value, 1)
    } else if a >= 10.0 {
        num(value, 2)
    } else {
        num(value, 4)
    }
}

/// Six significant digits, for values that differ in the last ones.
pub fn fine(value: f64) -> String {
    let a = value.abs();
    if value.fract() == 0.0 || !(1e-4..1e12).contains(&a) {
        auto(value)
    } else {
        num(value, (5.0 - a.log10().floor()).clamp(0.0, 9.0) as usize)
    }
}

pub fn pct(fraction: f64, decimals: usize) -> String {
    if !fraction.is_finite() {
        return "—".into();
    }
    encode_number(fraction, Number::Percent(decimals))
}

/// `p = 0,032` or `p < 0,001`.
pub fn p_value(p: f64) -> String {
    if !p.is_finite() {
        t!("p no disponible").into()
    } else if p < 0.001 {
        format!("p < {}", num(0.001, 3))
    } else {
        format!("p = {}", num(p, 3))
    }
}

/// Short axis labels: `2,5 M`, `120 mil`.
pub fn axis(v: f64) -> String {
    let a = v.abs();
    if a >= 1e9 {
        tf!("{} mil M", trimmed(v / 1e9))
    } else if a >= 1e6 {
        format!("{} M", trimmed(v / 1e6))
    } else if a >= 1e4 {
        tf!("{} mil", trimmed(v / 1e3))
    } else {
        trimmed(v)
    }
}

/// Removes the noise of binary fractions: 0.3 instead of 0.30000000000000004.
pub fn clean(v: f64) -> f64 {
    format!("{v:.12e}").parse().unwrap_or(v)
}

/// Up to three decimals, without padding zeros.
pub fn trimmed(v: f64) -> String {
    if v != 0.0 && v.abs() < 1e-3 {
        return auto(v);
    }
    let r = (v * 1e3).round();
    let decimals = if r % 1000.0 == 0.0 { 0 } else if r % 100.0 == 0.0 { 1 } else if r % 10.0 == 0.0 { 2 } else { 3 };
    num(v, decimals)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{render, Lang};

    fn es(s: String) -> String {
        render(&s, Lang::Es).into_owned()
    }

    #[test]
    fn spanish_numbers() {
        assert_eq!(es(num(1234567.891, 2)), "1.234.567,89");
        assert_eq!(es(num(1234.5, 1)), "1234,5");
        assert_eq!(es(num(-0.0001, 2)), "0,00");
        assert_eq!(es(num(-12.345, 1)), "-12,3");
        assert_eq!(es(p_value(0.0004)), "p < 0,001");
        assert_eq!(es(p_value(0.0321)), "p = 0,032");
        assert_eq!(es(pct(0.256, 1)), "25,6 %");
        assert_eq!(es(num(f64::NAN, 2)), "—");
        assert_eq!((es(axis(120_000.0)), es(axis(2.5e6)), es(axis(0.25))), ("120 mil".into(), "2,5 M".into(), "0,25".into()));
    }

    #[test]
    fn english_numbers() {
        let en = |s: String| render(&s, Lang::En).into_owned();
        assert_eq!(en(num(1234567.891, 2)), "1,234,567.89");
        assert_eq!(en(num(1234.5, 1)), "1,234.5");
        assert_eq!(en(auto(0.000012345)), "1.234e-5");
        assert_eq!(en(p_value(0.0321)), "p = 0.032");
        assert_eq!(en(axis(120_000.0)), "120 k");
    }
}
