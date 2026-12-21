//! Number formatting for Spanish texts (decimal comma, thin grouping).

/// Fixed decimals with thousands grouping: `1234.5` -> `1.234,50`.
pub fn num(value: f64, decimals: usize) -> String {
    if !value.is_finite() {
        return "—".into();
    }
    let raw = format!("{:.*}", decimals, value.abs());
    let (int, frac) = raw.split_once('.').unwrap_or((&raw, ""));
    let mut grouped = String::new();
    for (i, c) in int.chars().enumerate() {
        if i > 0 && (int.len() - i) % 3 == 0 && int.len() > 4 {
            grouped.push('.');
        }
        grouped.push(c);
    }
    let zero = raw.chars().all(|c| c == '0' || c == '.');
    let sign = if value < 0.0 && !zero { "-" } else { "" };
    if frac.is_empty() {
        format!("{sign}{grouped}")
    } else {
        format!("{sign}{grouped},{frac}")
    }
}

/// Compact representation with a sensible number of significant digits.
pub fn auto(value: f64) -> String {
    let a = value.abs();
    if !value.is_finite() {
        "—".into()
    } else if a != 0.0 && (a < 1e-4 || a >= 1e12) {
        format!("{value:.3e}").replace('.', ",")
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

pub fn pct(fraction: f64, decimals: usize) -> String {
    format!("{} %", num(fraction * 100.0, decimals))
}

/// `p = 0,032` or `p < 0,001`.
pub fn p_value(p: f64) -> String {
    if !p.is_finite() {
        "p no disponible".into()
    } else if p < 0.001 {
        "p < 0,001".into()
    } else {
        format!("p = {}", num(p, 3))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spanish_numbers() {
        assert_eq!(num(1234567.891, 2), "1.234.567,89");
        assert_eq!(num(1234.5, 1), "1234,5");
        assert_eq!(num(-0.0001, 2), "0,00");
        assert_eq!(num(-12.345, 1), "-12,3");
        assert_eq!(p_value(0.0004), "p < 0,001");
        assert_eq!(p_value(0.0321), "p = 0,032");
        assert_eq!(pct(0.256, 1), "25,6 %");
        assert_eq!(num(f64::NAN, 2), "—");
    }
}
