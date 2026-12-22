//! Financial functions, usable directly and from expressions.

use stataxis_core::t;
use stataxis_core::expr::FunctionDef;

/// Net present value with the first flow at time zero.
pub fn npv(rate: f64, flows: &[f64]) -> f64 {
    if rate <= -1.0 {
        return f64::NAN;
    }
    let v = 1.0 / (1.0 + rate);
    flows.iter().rev().fold(0.0, |acc, cf| acc * v + cf)
}

fn sign_changes(flows: impl Iterator<Item = f64>) -> usize {
    let mut last = 0.0f64;
    let mut count = 0;
    for f in flows.filter(|f| *f != 0.0) {
        if last * f < 0.0 {
            count += 1;
        }
        last = f;
    }
    count
}

/// Root of `f` in a bracketing interval (bisection safeguarded secant).
fn root(f: impl Fn(f64) -> f64, mut lo: f64, mut hi: f64) -> f64 {
    let (mut flo, mut fhi) = (f(lo), f(hi));
    if flo == 0.0 {
        return lo;
    }
    for i in 0..200 {
        let secant = hi - fhi * (hi - lo) / (fhi - flo);
        let inside = secant > lo && secant < hi;
        let x = if i % 3 != 2 && inside { secant } else { 0.5 * (lo + hi) };
        let fx = f(x);
        if fx == 0.0 || hi - lo <= 1e-14 * (1.0 + x.abs()) {
            return x;
        }
        if (fx > 0.0) == (flo > 0.0) {
            lo = x;
            flo = fx;
        } else {
            hi = x;
            fhi = fx;
        }
    }
    0.5 * (lo + hi)
}

/// Rate where `f` vanishes. With several solutions, the closest to 10%.
fn rate_root(f: impl Fn(f64) -> f64, changes: usize) -> f64 {
    if changes == 0 {
        return f64::NAN;
    }
    // Denser near the usual rates, sparse up to 100.000%.
    const GRID: [f64; 27] = [
        -0.999, -0.99, -0.95, -0.9, -0.8, -0.65, -0.5, -0.35, -0.2, -0.1, -0.05, 0.0, 0.05, 0.1, 0.15, 0.2, 0.3, 0.45, 0.7, 1.0, 1.6,
        2.5, 5.0, 10.0, 50.0, 200.0, 1_000.0,
    ];
    let mut best = f64::NAN;
    let mut prev = f(GRID[0]);
    for w in GRID.windows(2) {
        let next = f(w[1]);
        if prev.is_finite() && next.is_finite() && ((prev > 0.0) != (next > 0.0) || next == 0.0) {
            let r = root(&f, w[0], w[1]);
            if best.is_nan() || (r - 0.1).abs() < (best - 0.1).abs() {
                best = r;
            }
            if changes == 1 {
                break;
            }
        }
        prev = next;
    }
    best
}

/// Internal rate of return of periodic flows; NaN when it does not exist.
pub fn irr(flows: &[f64]) -> f64 {
    rate_root(|r| npv(r, flows), sign_changes(flows.iter().copied()))
}

/// Internal rate of return of `(flow, day)` pairs, annualised over 365 days.
pub fn xirr(flows: &[(f64, f64)]) -> f64 {
    let Some(first) = flows.iter().map(|f| f.1).reduce(f64::min) else { return f64::NAN };
    let mut sorted = flows.to_vec();
    sorted.sort_by(|a, b| a.1.total_cmp(&b.1));
    let f = |r: f64| sorted.iter().map(|(cf, d)| cf / (1.0 + r).powf((d - first) / 365.0)).sum::<f64>();
    rate_root(f, sign_changes(sorted.iter().map(|f| f.0)))
}

/// Modified internal rate of return.
pub fn mirr(finance: f64, reinvest: f64, flows: &[f64]) -> f64 {
    let n = flows.len();
    if n < 2 || finance <= -1.0 || reinvest <= -1.0 {
        return f64::NAN;
    }
    let negative: f64 = flows.iter().enumerate().filter(|f| *f.1 < 0.0).map(|(t, cf)| -cf / (1.0 + finance).powi(t as i32)).sum();
    let positive: f64 = flows.iter().enumerate().filter(|f| *f.1 > 0.0).map(|(t, cf)| cf * (1.0 + reinvest).powi((n - 1 - t) as i32)).sum();
    if negative == 0.0 || positive == 0.0 {
        return f64::NAN;
    }
    (positive / negative).powf(1.0 / (n - 1) as f64) - 1.0
}

/// Periods needed to recover the investment, interpolating inside the last
/// one; NaN when it is never recovered.
pub fn payback(flows: &[f64]) -> f64 {
    let mut acc = 0.0;
    let mut recovered = f64::NAN;
    for (t, cf) in flows.iter().enumerate() {
        let before = acc;
        acc += cf;
        if acc < 0.0 {
            recovered = f64::NAN;
        } else if recovered.is_nan() {
            recovered = if t == 0 || before >= 0.0 { t as f64 } else { t as f64 - 1.0 - before / cf };
        }
    }
    recovered
}

/// Present value of an annuity (spreadsheet sign convention).
pub fn pv(rate: f64, periods: f64, payment: f64, future: f64) -> f64 {
    if rate == 0.0 {
        return -(payment * periods + future);
    }
    let k = (1.0 + rate).powf(periods);
    -(payment * (k - 1.0) / rate + future) / k
}

/// Constant payment of a loan (spreadsheet sign convention).
pub fn pmt(rate: f64, periods: f64, present: f64, future: f64) -> f64 {
    if rate == 0.0 {
        return -(present + future) / periods;
    }
    let k = (1.0 + rate).powf(periods);
    -(present * k + future) * rate / (k - 1.0)
}

const MANY: usize = 10_000;

/// Functions added to the expression language of the risk models.
pub const FINANCE_FUNCTIONS: &[FunctionDef] = &[
    FunctionDef { name: "npv", min_args: 2, max_args: MANY, signature: "npv(tasa, flujo0, flujo1, …)", eval: |a| npv(a[0], &a[1..]) },
    FunctionDef { name: "irr", min_args: 2, max_args: MANY, signature: "irr(flujo0, flujo1, …)", eval: irr },
    FunctionDef {
        name: "xirr",
        min_args: 4,
        max_args: MANY,
        signature: t!("xirr(flujo0, día0, flujo1, día1, …)"),
        eval: |a| if a.len() % 2 == 0 { xirr(&a.chunks(2).map(|c| (c[0], c[1])).collect::<Vec<_>>()) } else { f64::NAN },
    },
    FunctionDef { name: "mirr", min_args: 4, max_args: MANY, signature: t!("mirr(tasa_financiación, tasa_reinversión, flujo0, …)"), eval: |a| mirr(a[0], a[1], &a[2..]) },
    FunctionDef { name: "payback", min_args: 2, max_args: MANY, signature: "payback(flujo0, flujo1, …)", eval: payback },
    FunctionDef { name: "pv", min_args: 3, max_args: 4, signature: "pv(tasa, periodos, pago[, valor_futuro])", eval: |a| pv(a[0], a[1], a[2], a.get(3).copied().unwrap_or(0.0)) },
    FunctionDef { name: "pmt", min_args: 3, max_args: 4, signature: "pmt(tasa, periodos, valor_actual[, valor_futuro])", eval: |a| pmt(a[0], a[1], a[2], a.get(3).copied().unwrap_or(0.0)) },
];

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64, tol: f64) {
        assert!((a - b).abs() < tol, "{a} != {b}");
    }

    #[test]
    fn present_value_and_rates() {
        close(npv(0.1, &[-100.0, 60.0, 60.0]), -100.0 + 60.0 / 1.1 + 60.0 / 1.21, 1e-12);
        // Documented spreadsheet example: 8,66%.
        close(irr(&[-70_000.0, 12_000.0, 15_000.0, 18_000.0, 21_000.0, 26_000.0]), 0.0866, 1e-4);
        close(irr(&[-100.0, 110.0]), 0.1, 1e-12);
        // Negative return: 1 + r is the positive root of 100 v² - 20 v - 20.
        close(irr(&[-100.0, 20.0, 20.0]), (20.0 + 8_400f64.sqrt()) / 200.0 - 1.0, 1e-9);
        assert!(irr(&[100.0, 10.0]).is_nan());
        // Two roots, 10% and 20%: the closest to 10% is reported.
        close(irr(&[-100.0, 230.0, -132.0]), 0.1, 1e-9);
        close(irr(&[-1.0, 500.0]), 499.0, 1e-6);
    }

    #[test]
    fn dated_rate() {
        // Documented spreadsheet example: 37,34%.
        let f = [(-10_000.0, 39_448.0), (2_750.0, 39_508.0), (4_250.0, 39_751.0), (3_250.0, 39_859.0), (2_750.0, 39_904.0)];
        close(xirr(&f), 0.373362535, 1e-8);
    }

    #[test]
    fn modified_rate_and_payback() {
        // Documented spreadsheet example: 12,61%.
        close(mirr(0.10, 0.12, &[-120_000.0, 39_000.0, 30_000.0, 21_000.0, 37_000.0, 46_000.0]), 0.126094, 1e-6);
        close(payback(&[-100.0, 40.0, 40.0, 40.0]), 2.5, 1e-12);
        assert!(payback(&[-100.0, 10.0]).is_nan());
        // A later negative cumulative balance cancels the earlier recovery.
        close(payback(&[-10.0, 20.0, -20.0, 20.0]), 2.5, 1e-12);
    }

    #[test]
    fn annuities() {
        close(pmt(0.08 / 12.0, 10.0, 10_000.0, 0.0), -1_037.03, 5e-3);
        close(pv(0.08 / 12.0, 240.0, 500.0, 0.0), -59_777.15, 5e-3);
        close(pmt(0.0, 4.0, 100.0, 0.0), -25.0, 1e-12);
    }
}
