//! Models fitted by reweighting: counts (Poisson), binary responses with a
//! probit link, and straight lines that resist outliers.

use crate::analysis::{action, binary_response, by_x, check, check_alpha, residual_charts, scatter};
use crate::anova::fit_summary;
use crate::effects::equation;
use crate::formula::{Design, Formula};
use crate::linear;
use faer::Mat;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;
use stataxis_core::format::{num, p_value, pct};
use stataxis_core::{t, tf, AnalysisResult, BarSeries, Cell, Chart, ChartData, LineSeries, Metric, Module, NumberFormat as Nf, PointSet, Result, ResultTable, RunContext, Section, StatError, Status, Table};
use stataxis_stats::descriptive::{box_group, median};
use stataxis_stats::dist::{chi2_sf, norm_cdf, norm_pdf, norm_quantile, norm_two_sided};
use stataxis_stats::linalg::{column, inverse_spd, solve_spd};
use statrs::function::gamma::ln_gamma;

fn default_alpha() -> f64 {
    0.05
}
fn default_threshold() -> f64 {
    0.5
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Family {
    Poisson,
    Probit,
}

impl Family {
    /// Mean, its derivative and the variance.
    fn mean(self, eta: f64) -> (f64, f64, f64) {
        match self {
            Family::Poisson => {
                let m = eta.min(700.0).exp();
                (m, m, m)
            }
            Family::Probit => {
                let m = norm_cdf(eta).clamp(1e-15, 1.0 - 1e-15);
                (m, norm_pdf(eta).max(1e-300), m * (1.0 - m))
            }
        }
    }
    fn log_likelihood(self, y: f64, mu: f64) -> f64 {
        match self {
            Family::Poisson => y * mu.ln() - mu - ln_gamma(y + 1.0),
            Family::Probit => y * mu.ln() + (1.0 - y) * (1.0 - mu).ln(),
        }
    }
    fn deviance(self, y: f64, mu: f64) -> f64 {
        let part = |a: f64, b: f64| if a > 0.0 { a * (a / b).ln() } else { 0.0 };
        match self {
            Family::Poisson => 2.0 * (part(y, mu) - (y - mu)),
            Family::Probit => 2.0 * (part(y, mu) + part(1.0 - y, 1.0 - mu)),
        }
    }
}

struct Glm {
    beta: Vec<f64>,
    covariance: Mat<f64>,
    mu: Vec<f64>,
    /// Working weights, for the leverages.
    weights: Vec<f64>,
    log_likelihood: f64,
    deviance: f64,
    iterations: usize,
}

/// Fisher scoring. `offset` is added to the linear predictor.
fn fit(x: &Mat<f64>, y: &[f64], offset: &[f64], family: Family, start: Vec<f64>) -> Result<Glm> {
    const CONTEXT: &str = t!("el modelo lineal generalizado");
    let (n, p) = (x.nrows(), x.ncols());
    let eta_of = |b: &[f64]| -> Vec<f64> { (0..n).map(|i| offset[i] + (0..p).map(|j| x[(i, j)] * b[j]).sum::<f64>()).collect() };
    let deviance = |eta: &[f64]| -> f64 { eta.iter().zip(y).map(|(e, y)| family.deviance(*y, family.mean(*e).0)).sum() };
    let mut beta = start;
    let mut eta = eta_of(&beta);
    let mut now = deviance(&eta);
    let mut converged = false;
    let mut iterations = 0;
    let information = |eta: &[f64]| {
        let w: Vec<f64> = eta.iter().map(|e| family.mean(*e)).map(|(_, d, v)| d * d / v).collect();
        (Mat::from_fn(p, p, |a, b| (0..n).map(|i| w[i] * x[(i, a)] * x[(i, b)]).sum::<f64>()), w)
    };
    while iterations < 100 && !converged {
        iterations += 1;
        let (info, _) = information(&eta);
        let grad: Vec<f64> = (0..p)
            .map(|j| {
                (0..n)
                    .map(|i| {
                        let (m, d, v) = family.mean(eta[i]);
                        x[(i, j)] * (y[i] - m) * d / v
                    })
                    .sum()
            })
            .collect();
        let separated = || StatError::invalid(t!("Los predictores separan por completo las dos clases: los coeficientes no tienen un valor finito. Usa la regresión logística con penalización L2."));
        let step = match solve_spd(info.as_ref(), column(&grad).as_ref(), CONTEXT) {
            Err(_) if family == Family::Probit && iterations > 1 => return Err(separated()),
            other => other?,
        };
        let mut size = 1.0;
        loop {
            let trial: Vec<f64> = (0..p).map(|j| beta[j] + size * step[(j, 0)]).collect();
            let e = eta_of(&trial);
            let d = deviance(&e);
            if d.is_finite() && d <= now + 1e-12 * (1.0 + now.abs()) {
                converged = (0..p).all(|j| (size * step[(j, 0)]).abs() <= 1e-9 * (trial[j].abs() + 1e-9));
                (beta, eta, now) = (trial, e, d);
                break;
            }
            size /= 2.0;
            if size < 1e-8 {
                converged = true;
                break;
            }
        }
        if family == Family::Probit && now < 1e-6 * n as f64 {
            return Err(separated());
        }
    }
    if !converged {
        return Err(StatError::NotConverged(CONTEXT.into()));
    }
    let (info, weights) = information(&eta);
    let mu: Vec<f64> = eta.iter().map(|e| family.mean(*e).0).collect();
    Ok(Glm { covariance: inverse_spd(info.as_ref(), CONTEXT)?, log_likelihood: y.iter().zip(&mu).map(|(y, m)| family.log_likelihood(*y, *m)).sum(), deviance: now, beta, mu, weights, iterations })
}

fn leverages(x: &Mat<f64>, g: &Glm) -> Vec<f64> {
    let p = x.ncols();
    (0..x.nrows()).map(|i| g.weights[i] * (0..p).map(|a| (0..p).map(|b| x[(i, a)] * g.covariance[(a, b)] * x[(i, b)]).sum::<f64>()).sum::<f64>()).collect()
}

/// Coefficients with Wald tests. `ratio` names the exponential, when it means something.
fn coefficients(names: &[String], b: &[f64], se: &[f64], alpha: f64, ratio: Option<&str>) -> ResultTable {
    let level = pct(1.0 - alpha, 0);
    let (low, high) = (tf!("IC {} inf.", level), tf!("IC {} sup.", level));
    let mut head = vec![(t!("Término"), Nf::Auto), (t!("Estimación"), Nf::Auto), (t!("Error est."), Nf::Auto), ("z", Nf::Auto), (t!("Valor p"), Nf::PValue), (low.as_str(), Nf::Auto), (high.as_str(), Nf::Auto)];
    head.extend(ratio.map(|r| (r, Nf::Auto)));
    let mut out = ResultTable::new("coefficients", t!("Coeficientes"), &head);
    let z = norm_quantile(1.0 - alpha / 2.0);
    for i in 0..b.len() {
        let mut row: Vec<Cell> = vec![names[i].as_str().into(), b[i].into(), se[i].into(), (b[i] / se[i]).into(), norm_two_sided(b[i] / se[i]).into(), (b[i] - z * se[i]).into(), (b[i] + z * se[i]).into()];
        row.extend(ratio.map(|_| Cell::from(b[i].exp())));
        out.push(row);
    }
    out
}

/// Chi-squared test of every term of the formula, dropping it from the model.
fn term_tests(d: &Design, offset: &[f64], family: Family, full: &Glm, scale: f64, f: &Formula) -> Result<ResultTable> {
    let mut out = ResultTable::new("terms", t!("Contraste de cada término (razón de verosimilitudes)"), &[(t!("Término"), Nf::Auto), ("χ²", Nf::Auto), (t!("Grados de libertad"), Nf::Integer), (t!("Valor p"), Nf::PValue)]);
    for k in 0..f.len() {
        let keep: Vec<usize> = (0..d.p()).filter(|j| d.owner[*j] != Some(k)).collect();
        let df = (d.p() - keep.len()) as f64;
        if keep.is_empty() || df == 0.0 {
            continue;
        }
        let x = Mat::from_fn(d.n(), keep.len(), |i, j| d.x[(i, keep[j])]);
        let part = fit(&x, &d.y, offset, family, keep.iter().map(|j| full.beta[*j]).collect())?;
        let chi = ((part.deviance - full.deviance) / scale).max(0.0);
        out.push(vec![f.term(k).into(), chi.into(), df.into(), chi2_sf(chi, df).into()]);
    }
    Ok(out)
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct PoissonParams {
    /// Fórmula con una respuesta de recuentos, como `defectos ~ turno + horas`.
    pub formula: String,
    /// Columna con la exposición (tiempo, superficie, tamaño del lote).
    #[serde(default)]
    pub exposure: Option<String>,
    /// Corrige los errores típicos por la dispersión observada (cuasi-Poisson).
    #[serde(default)]
    pub overdispersion: bool,
    #[serde(default = "default_alpha")]
    pub alpha: f64,
}

pub fn poisson(t: &Table, p: &PoissonParams, _: &RunContext) -> Result<AnalysisResult> {
    check_alpha(p.alpha)?;
    let f = Formula::parse(&p.formula)?;
    let mut d = f.design(t)?;
    if d.y.iter().any(|y| *y < 0.0 || y.fract() != 0.0) {
        return Err(StatError::invalid(t!("La respuesta debe ser un recuento: enteros desde 0.")));
    }
    let offset: Vec<f64> = match p.exposure.as_ref().filter(|e| !e.is_empty()) {
        Some(e) => {
            let v = t.numeric(e)?;
            let complete: Vec<usize> = (0..d.n()).filter(|i| v[d.rows[*i]].is_finite()).collect();
            d = d.keep(&complete);
            let v: Vec<f64> = d.rows.iter().map(|r| v[*r]).collect();
            if v.iter().any(|v| *v <= 0.0) {
                return Err(StatError::invalid(t!("La exposición debe ser positiva en todas las filas.")));
            }
            v.iter().map(|v| v.ln()).collect()
        }
        None => vec![0.0; d.n()],
    };
    let (n, k) = (d.n(), d.p());
    if n <= k {
        return Err(StatError::insufficient(t!("el modelo"), k + 1, n));
    }
    let total: f64 = d.y.iter().sum();
    if total == 0.0 {
        return Err(StatError::invalid(t!("Todos los recuentos son cero.")));
    }
    let rate = (total / offset.iter().map(|o| o.exp()).sum::<f64>()).ln();
    let mut start = vec![0.0; k];
    if d.intercept {
        start[0] = rate;
    }
    let g = fit(&d.x, &d.y, &offset, Family::Poisson, start)?;
    let df = (n - k) as f64;
    let pearson: f64 = d.y.iter().zip(&g.mu).map(|(y, m)| (y - m).powi(2) / m).sum();
    let dispersion = pearson / df;
    let scale = if p.overdispersion { dispersion } else { 1.0 };
    let null: f64 = d.y.iter().zip(&offset).map(|(y, o)| Family::Poisson.deviance(*y, (rate + o).exp())).sum();
    let model_df = (k - usize::from(d.intercept)) as f64;
    let chi = (null - g.deviance) / scale;
    let pv = chi2_sf(chi, model_df);
    let mut out = AnalysisResult::new(Module::Models, tf!("Regresión de Poisson · {}", d.response));
    out.subtitle = p.formula.trim().into();
    out.equation = equation(&format!("ln({})", d.response), d.names.iter().map(String::as_str).zip(g.beta.iter().copied()));
    out.metrics = vec![
        Metric::new("explained", t!("Desviación explicada"), 1.0 - g.deviance / null).format(Nf::Percent),
        Metric::new("deviance", t!("Desviación residual"), g.deviance),
        Metric::new("chi2", t!("χ² del modelo"), chi),
        Metric::new("p_value", t!("Valor p"), pv).format(Nf::PValue),
        Metric::new("dispersion", t!("Dispersión"), dispersion).tone(if dispersion > 1.5 { Status::Warn } else { Status::Ok }),
        Metric::new("aic", "AIC", 2.0 * k as f64 - 2.0 * g.log_likelihood),
        Metric::new("n", t!("Observaciones"), n).format(Nf::Integer),
    ];
    let se: Vec<f64> = (0..k).map(|j| (g.covariance[(j, j)] * scale).sqrt()).collect();
    out.tables.push(coefficients(&d.names, &g.beta, &se, p.alpha, Some(t!("Razón de tasas"))));
    if f.len() > 0 {
        out.tables.push(term_tests(&d, &offset, Family::Poisson, &g, scale, &f)?);
    }
    let h = leverages(&d.x, &g);
    let e: Vec<f64> = d.y.iter().zip(&g.mu).map(|(y, m)| (y - m) / m.sqrt()).collect();
    let r: Vec<f64> = d.y.iter().zip(&g.mu).zip(&h).map(|((y, m), h)| (y - m).signum() * (Family::Poisson.deviance(*y, *m).max(0.0) / (scale * (1.0 - h).max(1e-12))).sqrt()).collect();
    let most = d.y.iter().fold(0.0f64, |a, b| a.max(*b));
    let hi = g.mu.iter().fold(most, |a, b| a.max(*b));
    let simple = k == 2 && d.intercept && !d.names[1].contains('[') && p.exposure.as_ref().is_none_or(|e| e.is_empty());
    if simple {
        let x: Vec<f64> = (0..n).map(|i| d.x[(i, 1)]).collect();
        let (sx, s) = by_x(&x, &[&g.mu]);
        out.charts.push(Chart::new("fit", t!("Recuento medio estimado"), scatter(vec![PointSet::new(t!("Observaciones"), &x, &d.y)], vec![LineSeries::new(t!("Ajuste"), &sx, &s[0])], vec![], vec![])).labels(&d.names[1], &d.response));
    }
    out.charts.push(Chart::new("observed_fitted", t!("Observado frente a ajustado"), scatter(vec![PointSet::new(t!("Observaciones"), &g.mu, &d.y)], vec![LineSeries::new(t!("Predicción perfecta"), &[0.0, hi], &[0.0, hi]).dashed()], vec![], vec![])).labels(t!("Ajustado"), &d.response));
    if most <= 60.0 {
        let counts: Vec<f64> = (0..=most as usize).map(|c| d.y.iter().filter(|y| **y == c as f64).count() as f64).collect();
        let expected: Vec<f64> = (0..=most as usize).map(|c| g.mu.iter().map(|m| Family::Poisson.log_likelihood(c as f64, *m).exp()).sum()).collect();
        out.charts.push(
            Chart::new("counts", t!("Frecuencia de cada recuento"), ChartData::Bar { categories: (0..counts.len()).map(|c| c.to_string()).collect(), series: vec![BarSeries::new(t!("Observada"), counts)], horizontal: false, stacked: false, markers: vec![], lines: vec![BarSeries::new(t!("Esperada"), expected)] })
                .labels(&d.response, t!("Filas"))
                .section(Section::Diagnostics),
        );
    }
    residual_charts(&mut out, &g.mu, &e, &r);
    let mut c = if dispersion > 1.5 {
        check("dispersion", t!("Dispersión de Poisson"), if p.overdispersion { Status::Ok } else { Status::Violated }, if p.overdispersion { tf!("La varianza es {} veces la de Poisson; los errores típicos ya están corregidos.", num(dispersion, 2)) } else { tf!("La varianza es {} veces la de Poisson: los errores típicos son demasiado pequeños.", num(dispersion, 2)) })
    } else {
        check("dispersion", t!("Dispersión de Poisson"), Status::Ok, tf!("La varianza es {} veces la de Poisson, compatible con el modelo.", num(dispersion, 2)))
    };
    c.statistic = Some(dispersion);
    if c.status == Status::Violated {
        c.action = action(t!("Corregir la dispersión"), "models.poisson", json!({ "overdispersion": true }));
    }
    out.assumptions.push(c);
    out.interpretation.push(if pv < 0.05 { tf!("El modelo explica el {} de la desviación y es significativo ({}).", pct(1.0 - g.deviance / null, 1), p_value(pv)) } else { tf!("El modelo no mejora de forma significativa a una tasa constante ({}).", p_value(pv)) });
    for j in usize::from(d.intercept)..k {
        if norm_two_sided(g.beta[j] / se[j]) < p.alpha && out.interpretation.len() < 6 {
            let change = g.beta[j].exp() - 1.0;
            out.interpretation.push(if change >= 0.0 { tf!("Una unidad más de {} multiplica la tasa por {} (+{}).", d.names[j], num(1.0 + change, 3), pct(change, 1)) } else { tf!("Una unidad más de {} multiplica la tasa por {} (−{}).", d.names[j], num(1.0 + change, 3), pct(-change, 1)) });
        }
    }
    out.payload = json!({ "iterations": g.iterations });
    Ok(out)
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ProbitParams {
    /// Fórmula con una respuesta de dos valores.
    pub formula: String,
    #[serde(default = "default_threshold")]
    pub threshold: f64,
    #[serde(default = "default_alpha")]
    pub alpha: f64,
}

pub fn probit(t: &Table, p: &ProbitParams, _: &RunContext) -> Result<AnalysisResult> {
    check_alpha(p.alpha)?;
    if !(p.threshold > 0.0 && p.threshold < 1.0) {
        return Err(StatError::invalid(t!("El umbral debe estar entre 0 y 1.")));
    }
    let f = Formula::parse(&p.formula)?;
    let recoded = binary_response(t, &f.response_name())?;
    let d = f.design(recoded.as_ref().map_or(t, |r| &r.0))?;
    let positive = recoded.map_or_else(|| "1".to_string(), |r| r.1);
    if d.y.iter().any(|y| *y != 0.0 && *y != 1.0) {
        return Err(StatError::invalid(t!("La respuesta debe ser binaria (0 y 1). Crea una columna derivada, por ejemplo if(x > 10, 1, 0).")));
    }
    let (n, k) = (d.n(), d.p());
    let ones: f64 = d.y.iter().sum();
    let rate = ones / n as f64;
    if rate == 0.0 || rate == 1.0 {
        return Err(StatError::invalid(t!("La respuesta tiene una sola clase; se necesitan ceros y unos.")));
    }
    let mut start = vec![0.0; k];
    if d.intercept {
        start[0] = norm_quantile(rate);
    }
    let offset = vec![0.0; n];
    let g = fit(&d.x, &d.y, &offset, Family::Probit, start)?;
    let null = ones * rate.ln() + (n as f64 - ones) * (1.0 - rate).ln();
    let chi = 2.0 * (g.log_likelihood - null);
    let pv = chi2_sf(chi, (k - usize::from(d.intercept)) as f64);
    let (roc, auc) = crate::logistic::roc_curve(&g.mu, &d.y);
    let hits = g.mu.iter().zip(&d.y).filter(|(m, y)| (**m >= p.threshold) == (**y == 1.0)).count() as f64 / n as f64;
    let mut out = AnalysisResult::new(Module::Models, tf!("Regresión probit · {}", d.response));
    out.subtitle = p.formula.trim().into();
    out.equation = equation(&format!("Φ⁻¹(P({} = {positive}))", d.response), d.names.iter().map(String::as_str).zip(g.beta.iter().copied()));
    out.metrics = vec![
        Metric::new("auc", "AUC", auc),
        Metric::new("mcfadden", t!("R² de McFadden"), 1.0 - g.log_likelihood / null),
        Metric::new("lr", t!("Razón de verosimilitud"), chi),
        Metric::new("lr_p", t!("p (modelo)"), pv).format(Nf::PValue),
        Metric::new("accuracy", t!("Exactitud"), hits).format(Nf::Percent),
        Metric::new("aic", "AIC", 2.0 * k as f64 - 2.0 * g.log_likelihood),
        Metric::new("n", t!("Observaciones"), n).format(Nf::Integer),
    ];
    let se: Vec<f64> = (0..k).map(|j| g.covariance[(j, j)].sqrt()).collect();
    let mut c = coefficients(&d.names, &g.beta, &se, p.alpha, None);
    // Average change of the probability for one more unit.
    let density = g.mu.iter().map(|m| norm_pdf(norm_quantile(*m))).sum::<f64>() / n as f64;
    c.columns.push(stataxis_core::TableColumn { label: t!("Efecto marginal medio").into(), format: Nf::Auto });
    for (j, row) in c.rows.iter_mut().enumerate() {
        row.push(if d.intercept && j == 0 { Cell::Null } else { (density * g.beta[j]).into() });
    }
    out.tables.push(c);
    out.tables.push(term_tests(&d, &offset, Family::Probit, &g, 1.0, &f)?);
    if k == 2 && d.intercept && !d.names[1].contains('[') {
        let x: Vec<f64> = (0..n).map(|i| d.x[(i, 1)]).collect();
        let (lo, hi) = x.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| (a.min(*v), b.max(*v)));
        let xs: Vec<f64> = (0..=120).map(|i| lo + (hi - lo) * f64::from(i) / 120.0).collect();
        let ys: Vec<f64> = xs.iter().map(|x| norm_cdf(g.beta[0] + g.beta[1] * x)).collect();
        out.charts.push(Chart::new("fit", tf!("Probabilidad estimada de {} = {}", d.response, positive), scatter(vec![PointSet::new(t!("Observaciones"), &x, &d.y)], vec![LineSeries::new(t!("Ajuste"), &xs, &ys)], vec![], vec![])).labels(&d.names[1], t!("Probabilidad")));
        let z = norm_quantile(1.0 - p.alpha / 2.0);
        let level = pct(1.0 - p.alpha, 0);
        let mut doses = ResultTable::new("doses", tf!("Valor de {} para cada probabilidad", d.names[1]).as_str(), &[(t!("Probabilidad"), Nf::Percent), (&d.names[1], Nf::Auto), (&tf!("IC {} inf.", level), Nf::Auto), (&tf!("IC {} sup.", level), Nf::Auto)]);
        for q in [0.01, 0.05, 0.1, 0.25, 0.5, 0.75, 0.9, 0.95, 0.99] {
            let dose = (norm_quantile(q) - g.beta[0]) / g.beta[1];
            // Delta method.
            let (a, b) = (-1.0 / g.beta[1], -dose / g.beta[1]);
            let s = (a * a * g.covariance[(0, 0)] + 2.0 * a * b * g.covariance[(0, 1)] + b * b * g.covariance[(1, 1)]).sqrt();
            doses.push(vec![q.into(), dose.into(), (dose - z * s).into(), (dose + z * s).into()]);
        }
        out.tables.push(doses);
    }
    out.charts.push(
        Chart::new("roc", tf!("Curva ROC (AUC = {})", num(auc, 3)), scatter(vec![], vec![LineSeries::new(t!("Modelo"), &roc.0, &roc.1), LineSeries::new(t!("Azar"), &[0.0, 1.0], &[0.0, 1.0]).dashed()], vec![], vec![])).labels(t!("Tasa de falsos positivos"), t!("Sensibilidad")),
    );
    let class = |v: f64| g.mu.iter().zip(&d.y).filter(|(_, y)| **y == v).map(|(m, _)| *m).collect::<Vec<_>>();
    out.charts.push(Chart::new("classes", t!("Probabilidad estimada por clase observada"), ChartData::Box { groups: vec![box_group("0", &class(0.0)), box_group("1", &class(1.0))] }).labels(t!("Clase observada"), t!("Probabilidad")));
    let rare = ones.min(n as f64 - ones);
    let per = rare / (k as f64 - 1.0).max(1.0);
    out.assumptions.push(check("events", t!("Casos por coeficiente"), if per >= 10.0 { Status::Ok } else { Status::Warn }, tf!("Hay {} casos de la clase menos frecuente por coeficiente; se recomiendan al menos 10.", num(per, 1))));
    out.interpretation.push(tf!("Se modela la probabilidad de {} = {}.", d.response, positive));
    out.interpretation.push(if pv < 0.05 { tf!("El modelo mejora de forma significativa a una probabilidad constante ({}) y acierta el {} de los casos.", p_value(pv), pct(hits, 1)) } else { tf!("El modelo no mejora de forma significativa a una probabilidad constante ({}).", p_value(pv)) });
    Ok(out)
}

// ---------------------------------------------------------------------- robust

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Robust {
    #[default]
    Huber,
    /// Anula del todo los valores muy alejados.
    Bisquare,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct RobustParams {
    pub formula: String,
    #[serde(default)]
    pub method: Robust,
    #[serde(default = "default_alpha")]
    pub alpha: f64,
}

impl Robust {
    /// Usual constants, with 95 % efficiency for normal errors.
    fn weight(self, u: f64) -> f64 {
        match self {
            Robust::Huber => (1.345 / u.abs()).min(1.0),
            Robust::Bisquare if u.abs() < 4.685 => (1.0 - (u / 4.685).powi(2)).powi(2),
            Robust::Bisquare => 0.0,
        }
    }
    /// Derivative of u·w(u).
    fn slope(self, u: f64) -> f64 {
        match self {
            Robust::Huber => f64::from(u8::from(u.abs() <= 1.345)),
            Robust::Bisquare if u.abs() < 4.685 => {
                let v = (u / 4.685).powi(2);
                (1.0 - v) * (1.0 - 5.0 * v)
            }
            Robust::Bisquare => 0.0,
        }
    }
}

pub fn robust(t: &Table, p: &RobustParams, _: &RunContext) -> Result<AnalysisResult> {
    check_alpha(p.alpha)?;
    let f = Formula::parse(&p.formula)?;
    let d = f.design(t)?;
    let ols = linear::fit(&d, None, false, p.alpha)?;
    let (n, k) = (d.n(), d.p());
    let mut beta: Vec<f64> = ols.coefficients.iter().map(|c| c.estimate).collect();
    let residuals = |b: &[f64]| -> Vec<f64> { (0..n).map(|i| d.y[i] - (0..k).map(|j| d.x[(i, j)] * b[j]).sum::<f64>()).collect() };
    let spread = |e: &[f64]| median(&e.iter().map(|e| e.abs()).collect::<Vec<_>>()) / norm_quantile(0.75);
    let mut e = residuals(&beta);
    let size = d.y.iter().fold(0.0f64, |a, y| a.max(y.abs()));
    let mut converged = false;
    let mut iterations = 0;
    while iterations < 500 && !converged {
        iterations += 1;
        let s = spread(&e);
        if s <= 1e-12 * size {
            return Err(StatError::invalid(t!("Más de la mitad de los datos caen justo sobre el modelo: la escala robusta es cero.")));
        }
        let w: Vec<f64> = e.iter().map(|e| p.method.weight(e / s)).collect();
        let a = Mat::from_fn(k, k, |a, b| (0..n).map(|i| w[i] * d.x[(i, a)] * d.x[(i, b)]).sum::<f64>());
        let g: Vec<f64> = (0..k).map(|j| (0..n).map(|i| w[i] * d.x[(i, j)] * d.y[i]).sum()).collect();
        let next = solve_spd(a.as_ref(), column(&g).as_ref(), t!("la regresión robusta"))?;
        let next: Vec<f64> = (0..k).map(|j| next[(j, 0)]).collect();
        let e2 = residuals(&next);
        converged = e.iter().zip(&e2).all(|(a, b)| (a - b).abs() <= 1e-10 * s);
        (beta, e) = (next, e2);
    }
    if !converged {
        return Err(StatError::NotConverged(t!("la regresión robusta").into()));
    }
    let s = spread(&e);
    let w: Vec<f64> = e.iter().map(|e| p.method.weight(e / s)).collect();
    // Huber's covariance with its small-sample correction.
    let slopes: Vec<f64> = e.iter().map(|e| p.method.slope(e / s)).collect();
    let m = slopes.iter().sum::<f64>() / n as f64;
    let v = slopes.iter().map(|x| (x - m).powi(2)).sum::<f64>() / n as f64;
    let correction = 1.0 + k as f64 / n as f64 * v / (m * m);
    let psi: f64 = e.iter().zip(&w).map(|(e, w)| (e * w).powi(2)).sum();
    let factor = correction.powi(2) * psi / (n - k) as f64 / (m * m);
    let xtx = Mat::from_fn(k, k, |a, b| (0..n).map(|i| d.x[(i, a)] * d.x[(i, b)]).sum::<f64>());
    let inv = inverse_spd(xtx.as_ref(), t!("la regresión robusta"))?;
    let se: Vec<f64> = (0..k).map(|j| (factor * inv[(j, j)]).sqrt()).collect();
    let fitted: Vec<f64> = d.y.iter().zip(&e).map(|(y, e)| y - e).collect();
    let down: Vec<usize> = (0..n).filter(|i| w[*i] < 0.5).collect();
    let name = if p.method == Robust::Huber { "Huber" } else { t!("bicuadrada de Tukey") };
    let mut out = AnalysisResult::new(Module::Models, tf!("Regresión robusta · {}", d.response));
    out.subtitle = format!("{} · {name}", p.formula.trim());
    out.equation = equation(&d.response, d.names.iter().map(String::as_str).zip(beta.iter().copied()));
    out.metrics = vec![
        Metric::new("scale", t!("Escala robusta"), s),
        Metric::new("sigma_ols", t!("Error est. por mínimos cuadrados"), ols.sigma),
        Metric::new("downweighted", t!("Filas con peso < 0,5"), down.len()).format(Nf::Integer),
        Metric::new("iterations", t!("Iteraciones"), iterations).format(Nf::Integer),
        Metric::new("n", t!("Observaciones"), n).format(Nf::Integer),
    ];
    let mut c = coefficients(&d.names, &beta, &se, p.alpha, None);
    c.columns.push(stataxis_core::TableColumn { label: t!("Mínimos cuadrados").into(), format: Nf::Auto });
    c.rows.iter_mut().zip(&ols.coefficients).for_each(|(r, c)| r.push(c.estimate.into()));
    out.tables.push(c);
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|a, b| w[*a].total_cmp(&w[*b]));
    let mut low = ResultTable::new("weights", t!("Filas con menos peso"), &[(t!("Fila"), Nf::Integer), (t!("Observado"), Nf::Auto), (t!("Ajustado"), Nf::Auto), (t!("Residuo est."), Nf::Auto), (t!("Peso"), Nf::Auto)]);
    for i in order.into_iter().take(15).filter(|i| w[*i] < 1.0) {
        low.push(vec![t.row_number(d.rows[i]).into(), d.y[i].into(), fitted[i].into(), (e[i] / s).into(), w[i].into()]);
    }
    if !low.rows.is_empty() {
        out.tables.push(low);
    }
    let split = |low: bool, v: &[f64]| (0..n).filter(|i| (w[*i] < 0.5) == low).map(|i| v[i]).collect::<Vec<_>>();
    let sets = |x: &[f64]| {
        let mut out = vec![PointSet::new(t!("Observaciones"), &split(false, x), &split(false, &d.y))];
        if !down.is_empty() {
            out.push(PointSet::new(t!("Con poco peso"), &split(true, x), &split(true, &d.y)));
        }
        out
    };
    if k == 2 && d.intercept && !d.names[1].contains('[') {
        let x: Vec<f64> = (0..n).map(|i| d.x[(i, 1)]).collect();
        let (sx, l) = by_x(&x, &[&fitted, &ols.fitted]);
        out.charts.push(Chart::new("fit", t!("Recta robusta y recta de mínimos cuadrados"), scatter(sets(&x), vec![LineSeries::new(t!("Robusta"), &sx, &l[0]), LineSeries::new(t!("Mínimos cuadrados"), &sx, &l[1]).dashed()], vec![], vec![])).labels(&d.names[1], &d.response));
    }
    let (lo, hi) = fitted.iter().chain(&d.y).fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| (a.min(*v), b.max(*v)));
    out.charts.push(Chart::new("observed_fitted", t!("Observado frente a ajustado"), scatter(sets(&fitted), vec![LineSeries::new(t!("Predicción perfecta"), &[lo, hi], &[lo, hi]).dashed()], vec![], vec![])).labels(t!("Ajustado"), &d.response));
    out.charts.push(Chart::new("weights", t!("Peso de cada fila según su residuo"), scatter(vec![PointSet::new(t!("Observaciones"), &e.iter().map(|e| e / s).collect::<Vec<_>>(), &w)], vec![], vec![], vec![])).labels(t!("Residuo est."), t!("Peso")).section(Section::Diagnostics));
    residual_charts(&mut out, &fitted, &e, &e.iter().map(|e| e / s).collect::<Vec<_>>());
    let share = down.len() as f64 / n as f64;
    out.assumptions.push(check("outliers", t!("Valores atípicos"), if share == 0.0 { Status::Ok } else if share < 0.2 { Status::Ok } else { Status::Warn }, if share == 0.0 { t!("Ninguna fila pierde más de la mitad de su peso.").to_string() } else { tf!("{} filas ({}) pierden más de la mitad de su peso.", down.len(), pct(share, 1)) }));
    let leverage = ols.leverage.iter().filter(|h| **h > 3.0 * k as f64 / n as f64).count();
    if leverage > 0 {
        out.assumptions.push(check("leverage", t!("Apalancamiento"), Status::Warn, tf!("Hay {} filas con valores de los predictores muy alejados del resto; este método no protege frente a ellas.", leverage)));
    }
    let change = (0..k).map(|j| (beta[j] - ols.coefficients[j].estimate).abs() / ols.coefficients[j].std_error).fold(0.0, f64::max);
    out.interpretation.push(if change < 1.0 { t!("Los coeficientes apenas cambian respecto a mínimos cuadrados: los valores atípicos no mandan en el modelo.").to_string() } else { tf!("Algún coeficiente cambia {} errores típicos respecto a mínimos cuadrados: los valores atípicos influyen y conviene revisarlos.", num(change, 1)) });
    out.payload = json!({ "fit": fit_summary(&out.title, &out.subtitle, "models.robust", &d.response, &d.y, &fitted, k) });
    Ok(out)
}
