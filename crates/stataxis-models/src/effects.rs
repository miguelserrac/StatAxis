//! What a fitted regression says: its equation, the effect of each variable
//! and the best value of the quadratic ones.

use crate::formula::{At, Design, Formula};
use crate::linear::LinearFit;
use stataxis_core::format::{auto, num, pct};
use stataxis_core::table::ColumnData;
use stataxis_core::{t, tf, AnalysisResult, Band, Cell, Chart, ChartData, LineSeries, MeanSeries, NumberFormat as Nf, PointSet, Result, ResultTable, Table};
use stataxis_stats::dist::t_quantile;

/// Six significant digits without padding zeros.
pub(crate) fn coefficient(v: f64) -> String {
    if v == 0.0 || !(1e-4..1e9).contains(&v.abs()) {
        return auto(v);
    }
    let mut decimals = (5 - v.abs().log10().floor() as i32).max(0) as usize;
    let scaled = |d: usize| (v * 10f64.powi(d as i32)).round() / 10f64.powi(d as i32);
    let full = scaled(decimals);
    while decimals > 0 && scaled(decimals - 1) == full {
        decimals -= 1;
    }
    num(full, decimals)
}

/// `y = 2,5 + 1,2·x - 0,3·x^2`, with `(g = b)` for the categories.
pub fn equation<'a>(response: &str, terms: impl Iterator<Item = (&'a str, f64)>) -> String {
    let mut out = format!("{response} =");
    for (i, (name, b)) in terms.enumerate() {
        let sign = match (i, b < 0.0) {
            (0, false) => " ",
            (0, true) => " -",
            (_, false) => " + ",
            (_, true) => " - ",
        };
        out.push_str(sign);
        out.push_str(&coefficient(b.abs()));
        if name != t!("(Intercepto)") {
            let factors: Vec<String> = name
                .split(':')
                .map(|f| match f.strip_suffix(']').and_then(|f| f.split_once('[')) {
                    Some((var, level)) => format!("({var} = {level})"),
                    None if f.contains([' ', '+', '-', '/', '*']) && !f.ends_with(')') => format!("({f})"),
                    None => f.into(),
                })
                .collect();
            out.push('·');
            out.push_str(&factors.join("·"));
        }
    }
    out
}

struct Variable {
    name: String,
    levels: Option<Vec<String>>,
    low: f64,
    high: f64,
    base: At,
}

fn variables(t: &Table, f: &Formula, d: &Design) -> Result<Vec<Variable>> {
    f.predictors()?
        .into_iter()
        .map(|name| {
            let numeric = matches!(t.column(&name)?.data, ColumnData::Numeric(_));
            if f.is_categorical(&name, t)? {
                let factor = t.factor(&name)?;
                let mut uses = vec![0usize; factor.levels.len()];
                d.rows.iter().filter_map(|r| factor.codes[*r]).for_each(|c| uses[c] += 1);
                // The most frequent level stands for the variable in the other effects.
                let top = (0..uses.len()).rev().max_by_key(|i| uses[*i]).unwrap_or(0);
                let base = value_of(&factor.levels[top], numeric);
                return Ok(Variable { name, levels: Some(factor.levels), low: f64::NAN, high: f64::NAN, base });
            }
            let v = t.numeric(&name)?;
            let used: Vec<f64> = d.rows.iter().map(|r| v[*r]).collect();
            let low = used.iter().copied().fold(f64::INFINITY, f64::min);
            let high = used.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            Ok(Variable { name, levels: None, low, high, base: At::Number(used.iter().sum::<f64>() / used.len() as f64) })
        })
        .collect()
}

fn value_of(level: &str, numeric: bool) -> At {
    match level.parse() {
        Ok(v) if numeric => At::Number(v),
        _ => At::Level(level.into()),
    }
}

const STEPS: usize = 60;

pub fn describe(out: &mut AnalysisResult, t: &Table, f: &Formula, d: &Design, fit: &LinearFit, alpha: f64) -> Result<()> {
    let vars = variables(t, f, d)?;
    let q = t_quantile(1.0 - alpha / 2.0, fit.df_residual);
    let level = pct(1.0 - alpha, 0);
    let point = |k: usize, v: At| vars.iter().enumerate().map(|(i, x)| (x.name.clone(), if i == k { v.clone() } else { x.base.clone() })).collect::<Vec<_>>();
    // The straight line of a single predictor has its own chart.
    let alone = vars.len() == 1;
    if !(alone && d.p() <= 2 && vars[0].levels.is_none()) {
        for (k, v) in vars.iter().enumerate().take(10) {
            let title = if alone { tf!("Efecto de {} sobre {}", v.name, d.response) } else { tf!("Efecto de {} con el resto en su media o nivel más frecuente", v.name) };
            let id = format!("effect:{}", v.name);
            if let Some(levels) = &v.levels {
                if levels.len() > 40 {
                    continue;
                }
                let numeric = matches!(v.base, At::Number(_));
                let rows = f.at(t, &levels.iter().map(|l| point(k, value_of(l, numeric))).collect::<Vec<_>>())?;
                let fits: Vec<(f64, f64)> = rows.iter().map(|x| fit.at(x)).collect();
                let series = MeanSeries { name: tf!("Media e intervalo al {}", level), mean: fits.iter().map(|x| x.0).collect(), low: fits.iter().map(|x| x.0 - q * x.1).collect(), high: fits.iter().map(|x| x.0 + q * x.1).collect() };
                out.charts.push(Chart::new(&id, title, ChartData::Means { categories: levels.clone(), series: vec![series], legend: String::new() }).labels(&v.name, &d.response));
                continue;
            }
            let x: Vec<f64> = (0..=STEPS).map(|i| v.low + (v.high - v.low) * i as f64 / STEPS as f64).collect();
            let rows = f.at(t, &x.iter().map(|x| point(k, At::Number(*x))).collect::<Vec<_>>())?;
            let fits: Vec<(f64, f64)> = rows.iter().map(|x| fit.at(x)).collect();
            if fits.iter().any(|x| !x.0.is_finite()) {
                continue;
            }
            let curve = |half: &dyn Fn(f64) -> f64, sign: f64| fits.iter().map(|(m, s)| m + sign * half(*s)).collect::<Vec<f64>>();
            let mean_half = |s: f64| q * s;
            let new_half = |s: f64| q * (s * s + fit.sigma * fit.sigma).sqrt();
            let observed = if alone {
                let v = t.numeric(&v.name)?;
                vec![PointSet::new(t!("Observaciones"), &d.rows.iter().map(|r| v[*r]).collect::<Vec<_>>(), &d.y)]
            } else {
                vec![]
            };
            let data = ChartData::Scatter {
                points: observed,
                lines: vec![LineSeries::new(t!("Ajuste"), &x, &curve(&|_| 0.0, 1.0))],
                bands: vec![Band::new(t!("Predicción"), &x, &curve(&new_half, -1.0), &curve(&new_half, 1.0)), Band::new(t!("Confianza"), &x, &curve(&mean_half, -1.0), &curve(&mean_half, 1.0))],
                markers: vec![],
                vectors: vec![],
            };
            out.charts.push(Chart::new(&id, title, data).labels(&v.name, &d.response));
        }
    }
    optima(out, t, f, d, fit, &vars, q, &point)
}

/// Turning point of every variable with a linear and a quadratic term.
#[allow(clippy::too_many_arguments)]
fn optima(out: &mut AnalysisResult, t: &Table, f: &Formula, d: &Design, fit: &LinearFit, vars: &[Variable], q: f64, point: &dyn Fn(usize, At) -> Vec<(String, At)>) -> Result<()> {
    let found = f.quadratics();
    if found.is_empty() {
        return Ok(());
    }
    let mut table = ResultTable::new(
        "quadratic",
        t!("Óptimo de los efectos cuadráticos"),
        &[
            (t!("Variable"), Nf::Auto),
            ("b1", Nf::Auto),
            ("b2", Nf::Auto),
            (t!("Tipo"), Nf::Auto),
            (t!("Óptimo -b1/(2·b2)"), Nf::Auto),
            (t!("Mínimo observado"), Nf::Auto),
            (t!("Máximo observado"), Nf::Auto),
            (t!("Dentro del rango"), Nf::Auto),
            (t!("Predicción en el óptimo"), Nf::Auto),
            (t!("Predicción - 1,96·error est."), Nf::Auto),
            (t!("Predicción + 1,96·error est."), Nf::Auto),
            (t!("Predicción exacta inf."), Nf::Auto),
            (t!("Predicción exacta sup."), Nf::Auto),
        ],
    );
    for (name, linear, square) in found {
        let coef = |term: usize| d.owner.iter().position(|o| *o == Some(term)).map_or(f64::NAN, |i| fit.coefficients[i].estimate);
        let (b1, b2) = (coef(linear), coef(square));
        let best = -b1 / (2.0 * b2);
        let Some(k) = vars.iter().position(|v| v.name == name).filter(|_| best.is_finite()) else { continue };
        let v = &vars[k];
        let inside = best >= v.low && best <= v.high;
        let (m, se) = f.at(t, &[point(k, At::Number(best))])?.first().map_or((f64::NAN, f64::NAN), |x| fit.at(x));
        let kind = if b2 < 0.0 { t!("Máximo") } else { t!("Mínimo") };
        let (half, exact) = (1.96 * fit.sigma, q * (se * se + fit.sigma * fit.sigma).sqrt());
        table.push(vec![
            name.as_str().into(),
            b1.into(),
            b2.into(),
            kind.into(),
            best.into(),
            v.low.into(),
            v.high.into(),
            Cell::Bool(inside),
            m.into(),
            (m - half).into(),
            (m + half).into(),
            (m - exact).into(),
            (m + exact).into(),
        ]);
        out.interpretation.push(if inside {
            tf!("{} de {} en {} = {}: se espera {} con un intervalo de {} a {} (± 1,96 veces el error estándar de la estimación).", kind, d.response, name, auto(best), auto(m), auto(m - half), auto(m + half))
        } else {
            tf!("El punto de giro de {} ({}) cae fuera del rango observado ({} a {}): dentro de él el efecto solo sube o solo baja, y extrapolar no es fiable.", name, auto(best), auto(v.low), auto(v.high))
        });
    }
    out.tables.push(table);
    Ok(())
}
