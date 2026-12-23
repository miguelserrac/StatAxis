//! Robust design: signal-to-noise ratios of an orthogonal array.

use crate::analysis::check;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use stataxis_core::format::{auto, num};
use stataxis_core::{t, tf, AnalysisResult, Cell, Chart, ChartData, MeanSeries, Metric, Module, NumberFormat as Nf, Result, ResultTable, RunContext, StatError, Status, Table};
use stataxis_stats::descriptive::{mean, std_dev, variance};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Signal {
    /// Cuanto mayor, mejor.
    #[default]
    Larger,
    /// Cuanto menor, mejor.
    Smaller,
    /// Lo mejor es un valor nominal, con poca variación.
    Nominal,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct TaguchiParams {
    /// Columnas con la respuesta: una por cada repetición o condición de ruido.
    pub responses: Vec<String>,
    pub factors: Vec<String>,
    #[serde(default)]
    pub signal: Signal,
}

pub fn ratio(v: &[f64], signal: Signal) -> f64 {
    match signal {
        Signal::Larger => -10.0 * mean(&v.iter().map(|y| y.powi(-2)).collect::<Vec<_>>()).log10(),
        Signal::Smaller => -10.0 * mean(&v.iter().map(|y| y * y).collect::<Vec<_>>()).log10(),
        Signal::Nominal => 10.0 * (mean(v).powi(2) / variance(v)).log10(),
    }
}

pub fn taguchi(t: &Table, p: &TaguchiParams, _: &RunContext) -> Result<AnalysisResult> {
    let k = p.factors.len();
    if k < 2 || p.responses.is_empty() || p.factors.iter().any(|f| p.responses.contains(f)) {
        return Err(StatError::invalid(t!("Elige al menos dos factores y una columna de respuesta que no sea un factor.")));
    }
    let y = p.responses.iter().map(|r| t.numeric(r)).collect::<Result<Vec<_>>>()?;
    let f = p.factors.iter().map(|f| t.factor(f)).collect::<Result<Vec<_>>>()?;
    // Repetitions may be in columns, in rows or in both.
    let mut cells: BTreeMap<Vec<usize>, Vec<f64>> = BTreeMap::new();
    for i in 0..t.n_rows() {
        let Some(at) = f.iter().map(|f| f.codes[i]).collect::<Option<Vec<_>>>() else { continue };
        cells.entry(at).or_default().extend(y.iter().map(|c| c[i]).filter(|v| v.is_finite()));
    }
    cells.retain(|_, v| !v.is_empty());
    let n = cells.len();
    if n < 4 {
        return Err(StatError::insufficient(t!("el diseño robusto"), 4, n));
    }
    let least = cells.values().map(Vec::len).min().unwrap_or(0);
    if p.signal == Signal::Nominal && least < 2 {
        return Err(StatError::invalid(t!("La razón «nominal es mejor» necesita al menos dos repeticiones de cada corrida.")));
    }
    if p.signal == Signal::Larger && cells.values().flatten().any(|v| *v == 0.0) {
        return Err(StatError::invalid(t!("Con «mayor es mejor» ninguna respuesta puede ser cero.")));
    }
    let runs: Vec<(&Vec<usize>, f64, f64, f64)> = cells.iter().map(|(at, v)| (at, ratio(v, p.signal), mean(v), if v.len() > 1 { std_dev(v) } else { f64::NAN })).collect();
    if runs.iter().any(|r| !r.1.is_finite()) {
        return Err(StatError::invalid(t!("Alguna corrida no tiene variación entre repeticiones: su razón señal/ruido es infinita.")));
    }
    let total = mean(&runs.iter().map(|r| r.1).collect::<Vec<_>>());
    let center = mean(&runs.iter().map(|r| r.2).collect::<Vec<_>>());
    let level = |j: usize, l: usize, pick: fn(&(&Vec<usize>, f64, f64, f64)) -> f64| { let v: Vec<f64> = runs.iter().filter(|r| r.0[j] == l).map(pick).collect(); if v.is_empty() { f64::NAN } else { mean(&v) } };
    let ratios: Vec<Vec<f64>> = (0..k).map(|j| (0..f[j].levels.len()).map(|l| level(j, l, |r| r.1)).collect()).collect();
    let means: Vec<Vec<f64>> = (0..k).map(|j| (0..f[j].levels.len()).map(|l| level(j, l, |r| r.2)).collect()).collect();
    let spread = |v: &[f64]| { let w: Vec<f64> = v.iter().copied().filter(|v| v.is_finite()).collect(); w.iter().copied().fold(f64::NEG_INFINITY, f64::max) - w.iter().copied().fold(f64::INFINITY, f64::min) };
    let delta: Vec<f64> = ratios.iter().map(|r| spread(r)).collect();
    let best: Vec<usize> = ratios.iter().map(|r| (0..r.len()).filter(|l| r[*l].is_finite()).max_by(|a, b| r[*a].total_cmp(&r[*b])).unwrap_or(0)).collect();
    let mut rank: Vec<usize> = (0..k).collect();
    rank.sort_by(|a, b| delta[*b].total_cmp(&delta[*a]));

    let most = ratios.iter().map(Vec::len).max().unwrap_or(0);
    let headings: Vec<String> = (1..=most).map(|l| tf!("Nivel {}", l)).collect();
    let mut head = vec![(t!("Factor"), Nf::Auto)];
    head.extend(headings.iter().map(|h| (h.as_str(), Nf::Auto)));
    head.extend([(t!("Diferencia"), Nf::Auto), (t!("Importancia"), Nf::Integer), (t!("Mejor nivel"), Nf::Auto)]);
    let mut by = ResultTable::new("ratios", t!("Razón señal/ruido media de cada nivel (dB)"), &head);
    for j in 0..k {
        let mut r: Vec<Cell> = vec![p.factors[j].as_str().into()];
        r.extend((0..most).map(|l| ratios[j].get(l).map_or(Cell::Null, |v| (*v).into())));
        r.extend([delta[j].into(), (rank.iter().position(|x| *x == j).unwrap_or(0) + 1).into(), f[j].levels[best[j]].as_str().into()]);
        by.push(r);
    }
    head.truncate(most + 2);
    let mut bm = ResultTable::new("means", t!("Respuesta media de cada nivel"), &head);
    for j in 0..k {
        let mut r: Vec<Cell> = vec![p.factors[j].as_str().into()];
        r.extend((0..most).map(|l| means[j].get(l).map_or(Cell::Null, |v| (*v).into())));
        r.push(spread(&means[j]).into());
        bm.push(r);
    }
    let sst: f64 = runs.iter().map(|r| (r.1 - total).powi(2)).sum();
    let ss: Vec<f64> = (0..k).map(|j| (0..ratios[j].len()).filter(|l| ratios[j][*l].is_finite()).map(|l| runs.iter().filter(|r| r.0[j] == l).count() as f64 * (ratios[j][l] - total).powi(2)).sum()).collect();
    let dft: usize = f.iter().map(|f| f.levels.len() - 1).sum();
    let mut a = ResultTable::new("anova", t!("Contribución de cada factor a la razón señal/ruido"), &[(t!("Fuente"), Nf::Auto), (t!("Suma de cuadrados"), Nf::Auto), (t!("gl"), Nf::Integer), (t!("Contribución"), Nf::Percent)]);
    for j in 0..k {
        a.push(vec![p.factors[j].as_str().into(), ss[j].into(), (f[j].levels.len() - 1).into(), (ss[j] / sst).into()]);
    }
    let rest = sst - ss.iter().sum::<f64>();
    a.push(vec![t!("Resto").into(), rest.max(0.0).into(), (n - 1).saturating_sub(dft).into(), (rest.max(0.0) / sst).into()]);
    a.push(vec![t!("Total").into(), sst.into(), (n - 1).into(), 1.0.into()]);

    let predicted = total + (0..k).map(|j| ratios[j][best[j]] - total).sum::<f64>();
    let predicted_mean = center + (0..k).map(|j| means[j][best[j]] - center).sum::<f64>();
    let mut head: Vec<(&str, Nf)> = p.factors.iter().map(|f| (f.as_str(), Nf::Auto)).collect();
    head.extend([(t!("Repeticiones"), Nf::Integer), (t!("Media"), Nf::Auto), (t!("Desviación típica"), Nf::Auto), (t!("Señal/ruido (dB)"), Nf::Auto)]);
    let mut each = ResultTable::new("runs", t!("Razón señal/ruido de cada corrida"), &head);
    for ((at, v), r) in cells.iter().zip(&runs) {
        let mut row: Vec<Cell> = at.iter().zip(&f).map(|(l, f)| f.levels[*l].as_str().into()).collect();
        row.extend([v.len().into(), r.2.into(), r.3.into(), r.1.into()]);
        each.push(row);
    }
    let mut out = AnalysisResult::new(Module::Models, tf!("Diseño robusto de Taguchi · {}", p.responses.join(", ")));
    out.subtitle = match p.signal {
        Signal::Larger => t!("Mayor es mejor").into(),
        Signal::Smaller => t!("Menor es mejor").into(),
        Signal::Nominal => t!("Nominal es mejor").to_string(),
    };
    let list = (0..k).map(|j| format!("{} = {}", p.factors[j], f[j].levels[best[j]])).collect::<Vec<_>>().join(", ");
    out.metrics = vec![
        Metric::new("predicted", t!("Señal/ruido prevista (dB)"), predicted),
        Metric::new("mean", t!("Media prevista"), predicted_mean),
        Metric::new("average", t!("Señal/ruido media (dB)"), total),
        Metric::new("top", t!("Factor más influyente"), p.factors[rank[0]].as_str()),
        Metric::new("runs", t!("Corridas"), n).format(Nf::Integer),
    ];
    out.interpretation.push(tf!("La combinación más robusta es {}: se prevé una razón señal/ruido de {} dB, frente a una media de {}.", list, num(predicted, 2), num(total, 2)));
    out.interpretation.push(tf!("Lo que más influye es {} ({} dB de diferencia entre niveles) y lo que menos, {}.", p.factors[rank[0]], num(delta[rank[0]], 2), p.factors[rank[k - 1]]));
    if p.signal == Signal::Nominal {
        // The one that moves the mean without disturbing the ratio.
        let scale = (delta.iter().copied().fold(0.0, f64::max).max(1e-300), means.iter().map(|m| spread(m)).fold(0.0, f64::max).max(1e-300));
        if let Some(j) = (0..k).max_by(|a, b| (spread(&means[*a]) / scale.1 - delta[*a] / scale.0).total_cmp(&(spread(&means[*b]) / scale.1 - delta[*b] / scale.0))) {
            out.interpretation.push(tf!("Para llevar la media ({}) al valor nominal ajusta {}, el que más la cambia sin alterar apenas la razón señal/ruido.", auto(predicted_mean), p.factors[j]));
        }
    }
    let tried = cells.contains_key(&best);
    out.interpretation.push(if tried { t!("Esa combinación ya está entre las corridas.").into() } else { t!("Esa combinación no se ha probado: haz una corrida de confirmación antes de adoptarla.").to_string() });

    let plot = |v: &[Vec<f64>]| {
        let categories = (0..k).flat_map(|j| f[j].levels.iter().map(move |l| (j, l))).map(|(j, l)| format!("{} {l}", p.factors[j])).collect::<Vec<_>>();
        let mut start = 0;
        let series = (0..k)
            .map(|j| {
                let mut m = vec![f64::NAN; categories.len()];
                v[j].iter().enumerate().for_each(|(l, x)| m[start + l] = *x);
                start += v[j].len();
                MeanSeries { name: p.factors[j].clone(), low: vec![f64::NAN; m.len()], high: vec![f64::NAN; m.len()], mean: m }
            })
            .collect();
        ChartData::Means { categories, series, legend: String::new() }
    };
    out.charts.push(Chart::new("ratios", t!("Efecto de cada factor en la razón señal/ruido"), plot(&ratios)).labels("", "dB"));
    out.charts.push(Chart::new("means", t!("Efecto de cada factor en la media"), plot(&means)).labels("", t!("Media")));
    let balanced = (0..k).all(|i| (0..k).filter(|j| *j != i).all(|j| (0..f[i].levels.len()).all(|a| (0..f[j].levels.len()).all(|b| runs.iter().filter(|r| r.0[i] == a && r.0[j] == b).count() * f[i].levels.len() * f[j].levels.len() == n))));
    out.assumptions.push(if balanced { check("balance", t!("Matriz ortogonal"), Status::Ok, t!("Cada par de niveles aparece el mismo número de veces: los efectos se separan limpiamente.")) } else { check("balance", t!("Matriz ortogonal"), Status::Violated, t!("Los niveles no están equilibrados: las medias de un factor arrastran el efecto de los demás.")) });
    out.assumptions.push(check("additive", t!("Efectos aditivos"), if rest / sst > 0.25 { Status::Warn } else { Status::Ok }, tf!("El {} de la variación queda sin explicar por los efectos simples: son interacciones o error.", stataxis_core::format::pct(rest.max(0.0) / sst, 1))));
    if least < 2 {
        out.assumptions.push(check("repetitions", t!("Repeticiones"), Status::Warn, t!("Con una sola medida por corrida la razón señal/ruido solo recoge el nivel de la respuesta y no su variación.")));
    }
    out.tables = vec![by, bm, a, each];
    Ok(out)
}
