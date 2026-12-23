//! Markowitz portfolios solved as convex quadratic programs.

use stataxis_core::{t, tf};
use crate::analysis::check;
use crate::linear::parse_constraint;
use crate::problem::Relation;
use clarabel::algebra::CscMatrix;
use clarabel::solver::{DefaultSettings, DefaultSolver, IPSolver, NonnegativeConeT, SolverStatus, SupportedConeT, ZeroConeT};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;
use stataxis_core::format::{num, pct};
use stataxis_core::{
    AnalysisResult, BarSeries, Cell, Chart, ChartData, LineSeries, Metric, Module, NumberFormat as Nf, PointSet, Result, ResultTable,
    RunContext, Section, StatError, Status, Table,
};
use stataxis_stats::descriptive::{mean, quantile_sorted, sorted};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PortfolioGoal {
    /// Máxima ratio de Sharpe.
    #[default]
    MaxSharpe,
    /// Mínima volatilidad.
    MinVariance,
    /// Mínima volatilidad para una rentabilidad dada.
    TargetReturn,
    /// Máxima rentabilidad menos penalización por riesgo.
    RiskAversion,
}

fn default_periods() -> f64 {
    252.0
}
fn default_max() -> f64 {
    1.0
}
fn default_aversion() -> f64 {
    3.0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PortfolioParams {
    /// Columnas con las rentabilidades periódicas de cada activo.
    pub assets: Vec<String>,
    #[serde(default)]
    pub goal: PortfolioGoal,
    /// Periodos por año para anualizar.
    #[serde(default = "default_periods")]
    pub periods_per_year: f64,
    /// Rentabilidad anual sin riesgo.
    #[serde(default)]
    pub risk_free: f64,
    /// Peso mínimo de cada activo (negativo permite posiciones cortas).
    #[serde(default)]
    pub min_weight: f64,
    #[serde(default = "default_max")]
    pub max_weight: f64,
    /// Rentabilidad anual exigida cuando el objetivo es `target_return`.
    #[serde(default)]
    pub target_return: Option<f64>,
    /// Aversión al riesgo cuando el objetivo es `risk_aversion`.
    #[serde(default = "default_aversion")]
    pub risk_aversion: f64,
    /// Restricciones sobre los pesos, por ejemplo `Oro + Emergentes <= 0.3`.
    #[serde(default)]
    pub constraints: Vec<String>,
    /// Rentabilidades anuales esperadas; vacío para estimarlas de los datos.
    #[serde(default)]
    pub expected_returns: Vec<f64>,
    /// Matriz de covarianzas anual; vacía para estimarla de los datos.
    #[serde(default)]
    pub covariance: Vec<Vec<f64>>,
}

/// Rows `a·w <= b` (or `= b`) on the weights.
#[derive(Clone)]
struct Constraints {
    equal: Vec<(Vec<f64>, f64)>,
    less: Vec<(Vec<f64>, f64)>,
}

enum Outcome {
    Solved(Vec<f64>),
    Infeasible,
}

/// Minimises `½ x'Px + q'x` subject to the constraints.
fn solve_qp(p: &[Vec<f64>], q: &[f64], c: &Constraints) -> Result<Outcome> {
    let n = q.len();
    let (mut pi, mut pj, mut pv) = (vec![], vec![], vec![]);
    for (j, _) in q.iter().enumerate() {
        for (i, row) in p.iter().enumerate().take(j + 1) {
            if row[j] != 0.0 {
                pi.push(i);
                pj.push(j);
                pv.push(row[j]);
            }
        }
    }
    let rows: Vec<&(Vec<f64>, f64)> = c.equal.iter().chain(&c.less).collect();
    let (mut ai, mut aj, mut av) = (vec![], vec![], vec![]);
    for (i, (a, _)) in rows.iter().enumerate() {
        for (j, v) in a.iter().enumerate().filter(|v| *v.1 != 0.0) {
            ai.push(i);
            aj.push(j);
            av.push(*v);
        }
    }
    let b: Vec<f64> = rows.iter().map(|r| r.1).collect();
    let cones: Vec<SupportedConeT<f64>> = vec![ZeroConeT(c.equal.len()), NonnegativeConeT(c.less.len())];
    let settings = DefaultSettings { verbose: false, tol_gap_abs: 1e-10, tol_gap_rel: 1e-10, tol_feas: 1e-10, max_iter: 200, ..Default::default() };
    let mut s = DefaultSolver::new(&CscMatrix::new_from_triplets(n, n, pi, pj, pv), q, &CscMatrix::new_from_triplets(rows.len(), n, ai, aj, av), &b, &cones, settings)
        .map_err(|e| StatError::Solver(format!("{e:?}")))?;
    s.solve();
    match s.solution.status {
        SolverStatus::Solved | SolverStatus::AlmostSolved => Ok(Outcome::Solved(s.solution.x.clone())),
        SolverStatus::PrimalInfeasible | SolverStatus::AlmostPrimalInfeasible => Ok(Outcome::Infeasible),
        other => Err(StatError::Solver(tf!("el problema cuadrático terminó con estado {}.", format!("{:?}", other)))),
    }
}

struct Model {
    names: Vec<String>,
    mu: Vec<f64>,
    sigma: Vec<Vec<f64>>,
    constraints: Constraints,
}

impl Model {
    fn ret(&self, w: &[f64]) -> f64 {
        w.iter().zip(&self.mu).map(|(w, m)| w * m).sum()
    }
    fn vol(&self, w: &[f64]) -> f64 {
        self.sigma.iter().zip(w).map(|(r, wi)| wi * r.iter().zip(w).map(|(s, w)| s * w).sum::<f64>()).sum::<f64>().max(0.0).sqrt()
    }

    fn infeasible() -> StatError {
        StatError::invalid(t!("Ninguna cartera cumple todas las restricciones de pesos. Amplía los límites o revisa las condiciones."))
    }

    /// Mean-variance problem; `risk` = 0 only looks at the return.
    fn mean_variance(&self, risk: f64, reward: f64, target: Option<f64>) -> Result<Option<Vec<f64>>> {
        let p: Vec<Vec<f64>> = self.sigma.iter().map(|r| r.iter().map(|v| v * risk).collect()).collect();
        let q: Vec<f64> = self.mu.iter().map(|m| -m * reward).collect();
        let mut c = self.constraints.clone();
        if let Some(t) = target {
            c.less.push((self.mu.iter().map(|m| -m).collect(), -t));
        }
        Ok(match solve_qp(&p, &q, &c)? {
            Outcome::Solved(w) => Some(polish(w)),
            Outcome::Infeasible => None,
        })
    }

    /// Tangency portfolio through the homogeneous reformulation `y = k w`.
    fn max_sharpe(&self, risk_free: f64) -> Result<Vec<f64>> {
        let n = self.mu.len();
        let excess: Vec<f64> = self.mu.iter().map(|m| m - risk_free).collect();
        // Scaling keeps y and k close to one.
        let scale = excess.iter().fold(0.0f64, |m, v| m.max(v.abs())).max(1e-12);
        let extend = |a: &[f64], last: f64| a.iter().copied().chain([last]).collect::<Vec<_>>();
        let mut c = Constraints { equal: vec![(extend(&excess.iter().map(|e| e / scale).collect::<Vec<_>>(), 0.0), 1.0)], less: vec![] };
        c.equal.extend(self.constraints.equal.iter().map(|(a, b)| (extend(a, -b), 0.0)));
        c.less.extend(self.constraints.less.iter().map(|(a, b)| (extend(a, -b), 0.0)));
        c.less.push((extend(&vec![0.0; n], -1.0), 0.0));
        let top = self.sigma.iter().enumerate().map(|(i, r)| r[i]).fold(0.0, f64::max).max(1e-300);
        let mut p: Vec<Vec<f64>> = self.sigma.iter().map(|r| extend(&r.iter().map(|v| v / top).collect::<Vec<_>>(), 0.0)).collect();
        p.push(vec![0.0; n + 1]);
        match solve_qp(&p, &vec![0.0; n + 1], &c)? {
            Outcome::Solved(y) if y[n] > 1e-9 => Ok(polish(y[..n].iter().map(|v| v / y[n]).collect())),
            _ => Err(StatError::invalid(t!("Ninguna cartera permitida supera la rentabilidad sin riesgo, así que no hay ratio de Sharpe que maximizar. Prueba con mínima varianza."))),
        }
    }
}

/// Removes the interior-point dust and restores the budget.
fn polish(mut w: Vec<f64>) -> Vec<f64> {
    w.iter_mut().for_each(|v| {
        if v.abs() < 1e-7 {
            *v = 0.0;
        }
    });
    let s: f64 = w.iter().sum();
    if s > 0.5 {
        w.iter_mut().for_each(|v| *v /= s);
    }
    w
}

fn build(p: &PortfolioParams, table: Option<&Table>) -> Result<(Model, Vec<Vec<f64>>)> {
    let n = p.assets.len();
    if !(2..=200).contains(&n) {
        return Err(StatError::invalid(t!("Selecciona entre 2 y 200 activos.")));
    }
    if (0..n).any(|i| p.assets[..i].contains(&p.assets[i])) {
        return Err(StatError::invalid(t!("Hay activos repetidos.")));
    }
    if !(p.periods_per_year > 0.0 && p.periods_per_year.is_finite()) || !p.risk_free.is_finite() {
        return Err(StatError::invalid(t!("Revisa los periodos por año y la rentabilidad sin riesgo.")));
    }
    if !(p.min_weight <= p.max_weight) || p.min_weight * n as f64 > 1.0 + 1e-12 || p.max_weight * (n as f64) < 1.0 - 1e-12 {
        return Err(StatError::invalid(t!("Con esos pesos mínimo y máximo la cartera no puede sumar el 100 %.")));
    }
    let given = !p.expected_returns.is_empty() && !p.covariance.is_empty();
    let data = match table {
        Some(t) if !given || p.assets.iter().all(|a| t.has(a)) => {
            let d = t.complete_numeric(&p.assets)?;
            if d[0].len() < n + 2 {
                return Err(StatError::insufficient(t!("estimar las covarianzas"), n + 2, d[0].len()));
            }
            d
        }
        None if !given => return Err(StatError::invalid(t!("Selecciona un conjunto de datos con las rentabilidades de los activos."))),
        _ => vec![],
    };
    let mu = if p.expected_returns.is_empty() { data.iter().map(|c| mean(c) * p.periods_per_year).collect() } else { p.expected_returns.clone() };
    let sigma: Vec<Vec<f64>> = if p.covariance.is_empty() {
        let m: Vec<f64> = data.iter().map(|c| mean(c)).collect();
        let t = data[0].len();
        (0..n)
            .map(|i| (0..n).map(|j| (0..t).map(|k| (data[i][k] - m[i]) * (data[j][k] - m[j])).sum::<f64>() / (t - 1) as f64 * p.periods_per_year).collect())
            .collect()
    } else {
        p.covariance.clone()
    };
    if mu.len() != n || sigma.len() != n || sigma.iter().any(|r| r.len() != n) || mu.iter().chain(sigma.iter().flatten()).any(|v| !v.is_finite()) {
        return Err(StatError::invalid(t!("Las rentabilidades esperadas y las covarianzas deben tener un valor por activo.")));
    }
    for i in 0..n {
        if sigma[i][i] <= 0.0 || (0..i).any(|j| (sigma[i][j] - sigma[j][i]).abs() > 1e-9 * (1.0 + sigma[i][j].abs())) {
            return Err(StatError::invalid(tf!("La matriz de covarianzas no es válida: revisa «{}».", p.assets[i])));
        }
    }
    let m = faer::Mat::from_fn(n, n, |i, j| sigma[i][j]);
    let (values, _) = stataxis_stats::linalg::eigen_symmetric(m.as_ref())?;
    let top = values.iter().copied().fold(0.0, f64::max);
    if values.iter().any(|v| *v < -1e-8 * top) {
        return Err(StatError::invalid(t!("La matriz de covarianzas no es semidefinida positiva.")));
    }
    let unit = |i: usize, s: f64| (0..n).map(|j| if i == j { s } else { 0.0 }).collect::<Vec<_>>();
    let mut c = Constraints { equal: vec![(vec![1.0; n], 1.0)], less: vec![] };
    for i in 0..n {
        c.less.push((unit(i, 1.0), p.max_weight));
        c.less.push((unit(i, -1.0), -p.min_weight));
    }
    for text in p.constraints.iter().filter(|t| !t.trim().is_empty()) {
        for (e, relation, rhs) in parse_constraint(text, &BTreeMap::new())? {
            let mut a = vec![0.0; n];
            for (name, v) in e.terms {
                let i = p.assets.iter().position(|a| *a == name).ok_or_else(|| StatError::invalid(tf!("La restricción «{}» usa «{}», que no es un activo seleccionado.", text, name)))?;
                a[i] = v;
            }
            match relation {
                Relation::Le => c.less.push((a, rhs)),
                Relation::Ge => c.less.push((a.iter().map(|v| -v).collect(), -rhs)),
                Relation::Eq => c.equal.push((a, rhs)),
            }
        }
    }
    Ok((Model { names: p.assets.clone(), mu, sigma, constraints: c }, data))
}

pub fn portfolio(p: &PortfolioParams, table: Option<&Table>, ctx: &RunContext) -> Result<AnalysisResult> {
    const POINTS: usize = 30;
    let (m, data) = build(p, table)?;
    let n = m.names.len();
    let safest = m.mean_variance(1.0, 0.0, None)?.ok_or_else(Model::infeasible)?;
    let richest = m.mean_variance(0.0, 1.0, None)?.ok_or_else(Model::infeasible)?;
    let (r_lo, r_hi) = (m.ret(&safest), m.ret(&richest));
    let w = match p.goal {
        PortfolioGoal::MinVariance => safest.clone(),
        PortfolioGoal::MaxSharpe => m.max_sharpe(p.risk_free)?,
        PortfolioGoal::RiskAversion => {
            if !(p.risk_aversion > 0.0 && p.risk_aversion.is_finite()) {
                return Err(StatError::invalid(t!("La aversión al riesgo debe ser mayor que 0.")));
            }
            m.mean_variance(p.risk_aversion, 1.0, None)?.ok_or_else(Model::infeasible)?
        }
        PortfolioGoal::TargetReturn => {
            let t = p.target_return.ok_or_else(|| StatError::invalid(t!("Indica la rentabilidad anual exigida.")))?;
            m.mean_variance(1.0, 0.0, Some(t))?.ok_or_else(|| {
                StatError::invalid(tf!("Ninguna cartera permitida alcanza una rentabilidad del {}; el máximo es {}.", pct(t, 2), pct(r_hi, 2)))
            })?
        }
    };
    ctx.check()?;
    let mut frontier = vec![safest.clone()];
    for i in 1..POINTS {
        ctx.check()?;
        ctx.progress(i as f64 / POINTS as f64, t!("Trazando la frontera eficiente"));
        let t = r_lo + (r_hi - r_lo) * i as f64 / (POINTS - 1) as f64;
        // The last point sits on the edge, where rounding may cost feasibility.
        let t = t - 1e-9 * (1.0 + t.abs());
        if let Some(w) = m.mean_variance(1.0, 0.0, Some(t))? {
            frontier.push(w);
        }
    }
    let (ret, vol) = (m.ret(&w), m.vol(&w));
    let sharpe = |w: &[f64]| (m.ret(w) - p.risk_free) / m.vol(w);
    let equal = vec![1.0 / n as f64; n];
    let concentration = 1.0 / w.iter().map(|v| v * v).sum::<f64>();
    let mut out = AnalysisResult::new(
        Module::Solver,
        match p.goal {
            PortfolioGoal::MaxSharpe => t!("Cartera de máxima ratio de Sharpe"),
            PortfolioGoal::MinVariance => t!("Cartera de mínima varianza"),
            PortfolioGoal::TargetReturn => t!("Cartera con rentabilidad objetivo"),
            PortfolioGoal::RiskAversion => t!("Cartera según aversión al riesgo"),
        },
    );
    out.subtitle = m.names.join(", ");
    out.metrics = vec![
        Metric::new("return", t!("Rentabilidad esperada"), ret).format(Nf::Percent),
        Metric::new("volatility", t!("Volatilidad"), vol).format(Nf::Percent),
        Metric::new("sharpe", t!("Ratio de Sharpe"), sharpe(&w)),
        Metric::new("effective", t!("Activos efectivos"), concentration),
        Metric::new("var95", t!("VaR 95 % anual (normal)"), 1.644_854 * vol - ret).format(Nf::Percent),
    ];
    let cov: Vec<f64> = m.sigma.iter().map(|r| r.iter().zip(&w).map(|(s, w)| s * w).sum()).collect();
    let mut t = ResultTable::new("weights", t!("Pesos de la cartera"), &[(t!("Activo"), Nf::Auto), (t!("Peso"), Nf::Percent), (t!("Rentabilidad esperada"), Nf::Percent), (t!("Volatilidad"), Nf::Percent), (t!("Contribución al riesgo"), Nf::Percent)]);
    for i in 0..n {
        t.push(vec![m.names[i].as_str().into(), w[i].into(), m.mu[i].into(), m.sigma[i][i].sqrt().into(), (w[i] * cov[i] / (vol * vol)).into()]);
    }
    out.tables.push(t);
    let mut t = ResultTable::new("comparison", t!("Carteras de referencia"), &[(t!("Cartera"), Nf::Auto), (t!("Rentabilidad"), Nf::Percent), (t!("Volatilidad"), Nf::Percent), ("Sharpe", Nf::Auto)]);
    for (name, v) in [(t!("Seleccionada"), &w), (t!("Mínima varianza"), &safest), (t!("Máxima rentabilidad"), &richest), (t!("Pesos iguales"), &equal)] {
        t.push(vec![name.into(), m.ret(v).into(), m.vol(v).into(), sharpe(v).into()]);
    }
    out.tables.push(t);
    let mut heads = vec![(t!("Rentabilidad"), Nf::Percent), (t!("Volatilidad"), Nf::Percent)];
    heads.extend(m.names.iter().take(20).map(|n| (n.as_str(), Nf::Percent)));
    let mut t = ResultTable::new("frontier", t!("Frontera eficiente"), &heads).section(Section::Diagnostics);
    for f in &frontier {
        let mut row: Vec<Cell> = vec![m.ret(f).into(), m.vol(f).into()];
        row.extend(f.iter().take(20).map(|v| Cell::from(*v)));
        t.push(row);
    }
    out.tables.push(t);

    let (fx, fy): (Vec<f64>, Vec<f64>) = frontier.iter().map(|f| (m.vol(f), m.ret(f))).unzip();
    let vols: Vec<f64> = (0..n).map(|i| m.sigma[i][i].sqrt()).collect();
    let mut lines = vec![LineSeries::new(t!("Frontera eficiente"), &fx, &fy)];
    if p.goal == PortfolioGoal::MaxSharpe {
        let end = fx.last().copied().unwrap_or(vol).max(vol);
        lines.push(LineSeries::new(t!("Línea de mercado"), &[0.0, end], &[p.risk_free, p.risk_free + sharpe(&w) * end]).dashed());
    }
    out.charts.push(
        Chart::new(
            "frontier",
            t!("Frontera eficiente"),
            ChartData::Scatter {
                points: vec![PointSet::new(t!("Activos"), &vols, &m.mu), PointSet::new(t!("Pesos iguales"), &[m.vol(&equal)], &[m.ret(&equal)]), PointSet::new(t!("Seleccionada"), &[vol], &[ret])],
                lines,
                bands: vec![],
                markers: vec![],
                vectors: vec![],
            },
        )
        .labels(t!("Volatilidad anual"), t!("Rentabilidad anual esperada")),
    );
    let bar = |id: &str, title: &str, series: Vec<BarSeries>| {
        Chart::new(id, title, ChartData::Bar { categories: m.names.clone(), series, horizontal: true, stacked: false, markers: vec![], lines: vec![] })
    };
    out.charts.push(bar(
        "weights",
        t!("Peso y contribución al riesgo"),
        vec![BarSeries { name: t!("Peso").into(), values: w.clone(), ..Default::default() }, BarSeries { name: t!("Riesgo").into(), values: (0..n).map(|i| w[i] * cov[i] / (vol * vol)).collect(), ..Default::default() }],
    ));
    if n <= 20 {
        out.charts.push(
            Chart::new(
                "composition",
                t!("Composición a lo largo de la frontera"),
                ChartData::Bar {
                    categories: fy.iter().map(|r| pct(*r, 1)).collect(),
                    series: (0..n).map(|i| BarSeries { name: m.names[i].clone(), values: frontier.iter().map(|f| f[i]).collect(), ..Default::default() }).collect(),
                    horizontal: false,
                    stacked: true,
                    markers: vec![],
                    lines: vec![],
                },
            )
            .labels(t!("Rentabilidad esperada"), t!("Peso"))
            .section(Section::Diagnostics),
        );
        let corr: Vec<Vec<f64>> = (0..n).map(|i| (0..n).map(|j| m.sigma[i][j] / (vols[i] * vols[j])).collect()).collect();
        out.charts.push(Chart::new("correlation", t!("Correlación entre activos"), ChartData::Heatmap { x: m.names.clone(), y: m.names.clone(), values: corr, min: -1.0, max: 1.0 }).section(Section::Diagnostics));
    }
    if !data.is_empty() {
        history(&mut out, &data, &w, &equal);
        let t = data[0].len();
        let years = t as f64 / p.periods_per_year;
        out.assumptions.push(check(
            "sample",
            t!("Datos para estimar"),
            if t >= 10 * n && years >= 3.0 { Status::Ok } else { Status::Warn },
            tf!("{} periodos ({} años) para {} activos. Las medias históricas son muy imprecisas: el error típico de la rentabilidad anual ronda el {}.", t, num(years, 1), n, pct(vols.iter().sum::<f64>() / n as f64 / years.sqrt(), 1)),
        ));
    }
    let max = w.iter().copied().fold(0.0, f64::max);
    out.assumptions.push(check(
        "concentration",
        t!("Diversificación"),
        if max <= 0.5 { Status::Ok } else { Status::Warn },
        tf!("El mayor peso es del {} y la cartera equivale a {} activos repartidos por igual.{}", pct(max, 1), num(concentration, 1), if max > 0.5 { t!(" Un peso máximo por activo reduciría la dependencia de una sola estimación.") } else { "" }),
    ));
    out.interpretation.push(tf!("La cartera espera un {} anual con una volatilidad del {} (Sharpe {}).", pct(ret, 2), pct(vol, 2), num(sharpe(&w), 2)));
    let mut o: Vec<usize> = (0..n).filter(|i| w[*i].abs() > 1e-4).collect();
    o.sort_by(|a, b| w[*b].abs().total_cmp(&w[*a].abs()));
    out.interpretation.push(tf!("Composición: {}.", o.iter().take(8).map(|i| format!("{} {}", m.names[*i], pct(w[*i], 1))).collect::<Vec<_>>().join(", ")));
    let gain = m.vol(&equal) - vol;
    out.interpretation.push(tf!("Frente a repartir a partes iguales, la volatilidad es {} puntos {} y la rentabilidad esperada {} puntos {}.", num(gain.abs() * 100.0, 1), if gain >= 0.0 { t!("menor") } else { t!("mayor") }, num((ret - m.ret(&equal)).abs() * 100.0, 1), if ret >= m.ret(&equal) { t!("mayor") } else { t!("menor") }));
    out.payload = json!({ "weights": m.names.iter().cloned().zip(w.iter().map(|v| json!(v))).collect::<serde_json::Map<_, _>>() });
    Ok(out)
}

/// In-sample path of the portfolio with constant weights.
fn history(out: &mut AnalysisResult, data: &[Vec<f64>], w: &[f64], equal: &[f64]) {
    let t = data[0].len();
    let path = |w: &[f64]| {
        let r: Vec<f64> = (0..t).map(|k| data.iter().zip(w).map(|(c, w)| c[k] * w).sum()).collect();
        let mut v = 1.0;
        let growth: Vec<f64> = r.iter().map(|r| { v *= 1.0 + r; v }).collect();
        (r, growth)
    };
    let x: Vec<f64> = (1..=t).map(|i| i as f64).collect();
    let (r, g) = path(w);
    let (_, e) = path(equal);
    out.charts.push(
        Chart::new(
            "history",
            t!("Evolución histórica de 1 unidad invertida (mismos datos del ajuste)"),
            ChartData::Line { series: vec![LineSeries::new(t!("Seleccionada"), &x, &g), LineSeries::new(t!("Pesos iguales"), &x, &e).dashed()], bands: vec![], points: vec![], markers: vec![], x_axis: Default::default() },
        )
        .labels(t!("Periodo"), t!("Valor"))
        .section(Section::Validation),
    );
    let (mut peak, mut drawdown) = (1.0f64, 0.0f64);
    for v in &g {
        peak = peak.max(*v);
        drawdown = drawdown.max(1.0 - v / peak);
    }
    out.metrics.push(Metric::new("drawdown", t!("Caída máxima histórica"), drawdown).format(Nf::Percent));
    let s = sorted(&r);
    let k = (0.05 * t as f64).ceil().max(1.0) as usize;
    let mut table = ResultTable::new("history", t!("Riesgo histórico por periodo"), &[(t!("Medida"), Nf::Auto), (t!("Valor"), Nf::Percent)]).section(Section::Validation);
    table.push(vec![t!("VaR 95 %").into(), (-quantile_sorted(&s, 0.05)).into()]);
    table.push(vec![t!("CVaR 95 %").into(), (-mean(&s[..k])).into()]);
    table.push(vec![t!("Peor periodo").into(), (-s[0]).into()]);
    out.tables.push(table);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params() -> PortfolioParams {
        PortfolioParams {
            assets: ["A", "B", "C"].map(String::from).to_vec(),
            goal: PortfolioGoal::MinVariance,
            periods_per_year: 1.0,
            risk_free: 0.02,
            min_weight: -1.0,
            max_weight: 2.0,
            target_return: None,
            risk_aversion: 3.0,
            constraints: vec![],
            expected_returns: vec![0.06, 0.09, 0.12],
            covariance: vec![vec![0.0225, 0.006, 0.003], vec![0.006, 0.04, 0.012], vec![0.003, 0.012, 0.0625]],
        }
    }

    /// Weights proportional to `Σ⁻¹ v`.
    fn closed_form(p: &PortfolioParams, v: &[f64]) -> Vec<f64> {
        let m = faer::Mat::from_fn(3, 3, |i, j| p.covariance[i][j]);
        let b = faer::Mat::from_fn(3, 1, |i, _| v[i]);
        let x = stataxis_stats::linalg::solve(m.as_ref(), b.as_ref(), "x").unwrap();
        let s: f64 = (0..3).map(|i| x[(i, 0)]).sum();
        (0..3).map(|i| x[(i, 0)] / s).collect()
    }

    fn weights(p: &PortfolioParams) -> Vec<f64> {
        let r = portfolio(p, None, &RunContext::default()).unwrap();
        r.tables[0].rows.iter().map(|r| r[1].as_f64().unwrap()).collect()
    }

    fn close(a: &[f64], b: &[f64]) {
        assert!(a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-5), "{a:?} != {b:?}");
    }

    #[test]
    fn unconstrained_portfolios_have_closed_form() {
        let mut p = params();
        close(&weights(&p), &closed_form(&p, &[1.0; 3]));
        p.goal = PortfolioGoal::MaxSharpe;
        close(&weights(&p), &closed_form(&p, &[0.04, 0.07, 0.10]));
    }

    #[test]
    fn constraints_and_targets() {
        let mut p = params();
        (p.min_weight, p.max_weight, p.goal, p.target_return) = (0.0, 0.6, PortfolioGoal::TargetReturn, Some(0.1));
        p.constraints = vec!["C <= 0.5".into()];
        let r = portfolio(&p, None, &RunContext::default()).unwrap();
        assert!((r.metric("return").unwrap() - 0.1).abs() < 1e-6);
        let w = weights(&p);
        assert!(w[2] <= 0.5 + 1e-7 && (w.iter().sum::<f64>() - 1.0).abs() < 1e-9 && w.iter().all(|w| *w >= -1e-9));
        p.target_return = Some(0.119);
        assert!(portfolio(&p, None, &RunContext::default()).unwrap_err().to_string().contains("máximo"));
        p.constraints = vec!["Z <= 0.5".into()];
        assert!(portfolio(&p, None, &RunContext::default()).is_err());
        let mut bad = params();
        bad.covariance[0][1] = 1.0;
        assert!(portfolio(&bad, None, &RunContext::default()).is_err());
        let mut low = params();
        (low.goal, low.risk_free, low.min_weight, low.max_weight) = (PortfolioGoal::MaxSharpe, 0.5, 0.0, 1.0);
        assert!(portfolio(&low, None, &RunContext::default()).is_err());
    }

    #[test]
    fn frontier_is_monotone() {
        let mut p = params();
        p.min_weight = 0.0;
        p.max_weight = 1.0;
        let r = portfolio(&p, None, &RunContext::default()).unwrap();
        let f = r.tables.iter().find(|t| t.id == "frontier").unwrap();
        assert_eq!(f.rows.len(), 30);
        assert!(f.rows.windows(2).all(|w| w[1][0].as_f64() > w[0][0].as_f64() && w[1][1].as_f64().unwrap() >= w[0][1].as_f64().unwrap() - 1e-9));
    }
}
