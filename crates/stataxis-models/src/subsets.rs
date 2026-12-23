//! Every model that can be made with the terms of a formula.

use crate::analysis::{action, check};
use crate::factorial::aic;
use crate::formula::Formula;
use crate::linear;
use faer::Mat;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;
use stataxis_core::format::{num, pct};
use stataxis_core::{t, tf, AnalysisResult, Chart, ChartData, LineSeries, Metric, Module, NumberFormat as Nf, PointSet, Result, ResultTable, RunContext, StatError, Status, Table};

/// Terms that still give an answer in seconds.
const MOST: usize = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Rank {
    #[default]
    AdjustedR2,
    /// Cp de Mallows.
    Cp,
    Aic,
    Bic,
}

fn default_shown() -> usize {
    5
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SubsetsParams {
    /// Fórmula con todos los términos candidatos (hasta 20).
    pub formula: String,
    #[serde(default)]
    pub criterion: Rank,
    /// Modelos que se muestran de cada tamaño.
    #[serde(default = "default_shown")]
    pub per_size: usize,
}

struct Search<'a> {
    /// Columns of every term.
    terms: &'a [Vec<usize>],
    keep: usize,
    /// Best models of each number of terms: sum of squares, terms, coefficients.
    best: Vec<Vec<(f64, u32, usize)>>,
    seen: u64,
    ctx: &'a RunContext,
}

impl Search<'_> {
    /// `s` holds what is left of the cross products once the chosen columns
    /// are taken out; the response is its last row.
    fn visit(&mut self, s: &Mat<f64>, from: usize, chosen: u32, p: usize, scale: &[f64]) -> Result<()> {
        self.seen += 1;
        if self.seen % 4096 == 0 {
            self.ctx.check()?;
        }
        let y = s.nrows() - 1;
        let list = &mut self.best[chosen.count_ones() as usize];
        let at = list.partition_point(|m| m.0 <= s[(y, y)]);
        if at < self.keep {
            list.insert(at, (s[(y, y)], chosen, p));
            list.truncate(self.keep);
        }
        for t in from..self.terms.len() {
            let mut next = s.clone();
            let mut full = true;
            for c in &self.terms[t] {
                let d = next[(*c, *c)];
                if d <= 1e-10 * scale[*c] {
                    full = false;
                    break;
                }
                let row: Vec<f64> = (0..=y).map(|j| next[(*c, j)]).collect();
                for i in 0..=y {
                    for j in 0..=y {
                        next[(i, j)] -= row[i] * row[j] / d;
                    }
                }
            }
            // Terms that repeat what the others say give no new model.
            if full {
                self.visit(&next, t + 1, chosen | 1 << t, p + self.terms[t].len(), scale)?;
            }
        }
        Ok(())
    }
}

pub fn subsets(t: &Table, p: &SubsetsParams, ctx: &RunContext) -> Result<AnalysisResult> {
    let f = Formula::parse(&p.formula)?;
    if !(2..=MOST).contains(&f.len()) {
        return Err(StatError::invalid(tf!("Se necesitan entre 2 y {} términos; la fórmula tiene {}.", MOST, f.len())));
    }
    if !(1..=50).contains(&p.per_size) {
        return Err(StatError::invalid(t!("Los modelos por tamaño deben estar entre 1 y 50.")));
    }
    let d = f.design(t)?;
    let full = linear::fit(&d, None, false, 0.05)?;
    let n = d.n();
    let first = usize::from(d.intercept);
    let center = |v: Vec<f64>| {
        let m = if d.intercept { v.iter().sum::<f64>() / n as f64 } else { 0.0 };
        v.into_iter().map(|x| x - m).collect::<Vec<_>>()
    };
    let mut cols: Vec<Vec<f64>> = (first..d.p()).map(|j| center((0..n).map(|i| d.x[(i, j)]).collect())).collect();
    cols.push(center(d.y.clone()));
    let s = Mat::from_fn(cols.len(), cols.len(), |i, j| cols[i].iter().zip(&cols[j]).map(|(a, b)| a * b).sum::<f64>());
    let scale: Vec<f64> = (0..cols.len()).map(|i| s[(i, i)]).collect();
    let sst = scale[cols.len() - 1];
    let terms: Vec<Vec<usize>> = (0..f.len()).map(|k| (first..d.p()).filter(|j| d.owner[*j] == Some(k)).map(|j| j - first).collect()).collect();
    let mut search = Search { terms: &terms, keep: p.per_size, best: vec![vec![]; f.len() + 1], seen: 0, ctx };
    search.visit(&s, 0, 0, first, &scale)?;
    let seen = search.seen;
    let s2 = full.sigma.powi(2);
    let measures = |sse: f64, k: usize| {
        let df = (n - k) as f64;
        let a = aic(sse, n, k);
        (1.0 - sse / sst, 1.0 - (sse / df) / (sst / (n - first) as f64), sse / s2 - n as f64 + 2.0 * k as f64, a, a + k as f64 * ((n as f64).ln() - 2.0), (sse / df).sqrt())
    };
    let loss = |sse: f64, k: usize| {
        let m = measures(sse, k);
        match p.criterion {
            Rank::AdjustedR2 => -m.1,
            Rank::Cp => m.2,
            Rank::Aic => m.3,
            Rank::Bic => m.4,
        }
    };
    let mut models: Vec<(f64, u32, usize)> = search.best.into_iter().flatten().filter(|m| m.1 != 0).collect();
    models.sort_by(|a, b| loss(a.0, a.2).total_cmp(&loss(b.0, b.2)));
    let inside = |mask: u32| (0..f.len()).filter(|k| mask >> k & 1 == 1).collect::<Vec<_>>();
    let names = |mask: u32| inside(mask).iter().map(|k| f.term(*k)).collect::<Vec<_>>().join(" + ");
    let best = models[0];
    let formula = f.with_terms(&inside(best.1));
    let label = match p.criterion {
        Rank::AdjustedR2 => t!("R² ajustado"),
        Rank::Cp => t!("Cp de Mallows"),
        Rank::Aic => "AIC",
        Rank::Bic => "BIC",
    };
    let mut out = AnalysisResult::new(Module::Models, tf!("Todos los subconjuntos · {}", d.response));
    out.subtitle = p.formula.trim().into();
    let m = measures(best.0, best.2);
    out.metrics = vec![
        Metric::new("models", t!("Modelos comparados"), seen as usize).format(Nf::Integer),
        Metric::new("terms", t!("Términos del mejor"), inside(best.1).len()).format(Nf::Integer),
        Metric::new("adj_r2", t!("R² ajustado"), m.1),
        Metric::new("cp", t!("Cp de Mallows"), m.2),
        Metric::new("aic", "AIC", m.3),
        Metric::new("bic", "BIC", m.4),
        Metric::new("n", t!("Observaciones"), n).format(Nf::Integer),
    ];
    let mut table = ResultTable::new("models", &tf!("Mejores modelos por {}", label), &[(t!("Modelo"), Nf::Auto), (t!("Términos"), Nf::Integer), (t!("Coeficientes"), Nf::Integer), ("R²", Nf::Percent), (t!("R² ajustado"), Nf::Percent), (t!("Cp de Mallows"), Nf::Auto), ("AIC", Nf::Auto), ("BIC", Nf::Auto), (t!("Error est. residual"), Nf::Auto)]);
    for (sse, mask, k) in &models {
        let m = measures(*sse, *k);
        table.push(vec![names(*mask).into(), inside(*mask).len().into(), (*k).into(), m.0.into(), m.1.into(), m.2.into(), m.3.into(), m.4.into(), m.5.into()]);
    }
    table.strong.push(0);
    out.tables.push(table);
    let mut use_ = ResultTable::new("importance", t!("Presencia de cada término en los diez mejores"), &[(t!("Término"), Nf::Auto), (t!("Modelos"), Nf::Integer), (t!("En el mejor"), Nf::Auto)]);
    let top = &models[..models.len().min(10)];
    for k in 0..f.len() {
        use_.push(vec![f.term(k).into(), top.iter().filter(|m| m.1 >> k & 1 == 1).count().into(), stataxis_core::Cell::Bool(best.1 >> k & 1 == 1)]);
    }
    out.tables.push(use_);
    let line = |title: &str, id: &str, y: &dyn Fn(&(f64, u32, usize)) -> f64, high: bool, reference: bool| {
        let x: Vec<f64> = models.iter().map(|m| m.2 as f64).collect();
        let v: Vec<f64> = models.iter().map(y).collect();
        let mut sizes: Vec<usize> = models.iter().map(|m| m.2).collect();
        sizes.sort_unstable();
        sizes.dedup();
        let edge: Vec<f64> = sizes.iter().map(|s| models.iter().filter(|m| m.2 == *s).map(y).fold(if high { f64::NEG_INFINITY } else { f64::INFINITY }, |a, b| if high { a.max(b) } else { a.min(b) })).collect();
        let sx: Vec<f64> = sizes.iter().map(|s| *s as f64).collect();
        let mut lines = vec![LineSeries::new(t!("Mejor de cada tamaño"), &sx, &edge)];
        if reference {
            lines.push(LineSeries::new("Cp = p", &sx, &sx).dashed());
        }
        Chart::new(id, title, ChartData::Scatter { points: vec![PointSet::new(t!("Modelos"), &x, &v).labelled(models.iter().map(|m| names(m.1)).collect())], lines, bands: vec![], markers: vec![], vectors: vec![] }).labels(t!("Coeficientes"), title)
    };
    out.charts.push(line(t!("R² ajustado"), "adj_r2", &|m| measures(m.0, m.2).1, true, false));
    // Poor models would squash the ones that matter.
    out.charts.push(line(t!("Cp de Mallows"), "cp", &|m| measures(m.0, m.2).2, false, true));
    out.charts.push(line("BIC", "bic", &|m| measures(m.0, m.2).4, false, false));
    out.interpretation.push(tf!("El mejor modelo por {} es {}, con un R² ajustado del {}.", label, formula, pct(m.1, 1)));
    let close = models.iter().skip(1).filter(|x| measures(x.0, x.2).3 - m.3 < 2.0).count();
    if close > 0 {
        out.interpretation.push(tf!("Modelos con un AIC a menos de 2 unidades del elegido, igual de defendibles: {}.", close));
    }
    if m.2 > best.2 as f64 + 2.0 {
        out.interpretation.push(tf!("Su Cp ({}) es bastante mayor que su número de coeficientes ({}): faltan términos útiles.", num(m.2, 1), best.2));
    }
    let mut c = check("selection", t!("Inferencia tras la selección"), Status::Warn, t!("Los valores p del modelo final son optimistas, porque los mismos datos han servido para elegir los términos. Confírmalo con datos nuevos si es posible."));
    c.action = action(t!("Abrir como regresión"), "models.regression", json!({ "formula": formula }));
    out.assumptions.push(c);
    Ok(out)
}
