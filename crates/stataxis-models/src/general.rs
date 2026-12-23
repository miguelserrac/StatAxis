//! General linear model: covariates, nested factors, random factors and
//! repeated measures. Every effect is tested against the error that its
//! expected mean square asks for, so the designs need not be balanced.

use crate::analysis::{action, check, check_alpha, residual_charts, scatter};
use crate::anova::fit_summary;
use faer::Mat;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;
use stataxis_core::format::{num, p_value, pct};
use stataxis_core::{t, tf, AnalysisResult, Cell, Chart, ChartData, LineSeries, MeanSeries, Metric, Module, NumberFormat as Nf, PointSet, Result, ResultTable, RunContext, Section, StatError, Status, Table};
use stataxis_stats::descriptive::mean;
use stataxis_stats::dist::{chi2_sf, f_sf, t_quantile, t_two_sided};
use stataxis_stats::linalg::{eigen_symmetric, inverse_spd, solve};
use stataxis_stats::normality::recommended;
use stataxis_stats::studentized::studentized_range_sf;
use std::collections::BTreeMap;

fn default_alpha() -> f64 {
    0.05
}
fn default_order() -> usize {
    2
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct GeneralParams {
    pub response: String,
    /// Factores: sus valores se tratan como categorías.
    pub factors: Vec<String>,
    /// Factores cuyos niveles son una muestra de otros posibles, como operarios, lotes o sujetos.
    #[serde(default)]
    pub random: Vec<String>,
    /// Anidamientos, como `lote(proveedor)` o `sujeto(grupo)`.
    #[serde(default)]
    pub nested: Vec<String>,
    /// Covariables numéricas.
    #[serde(default)]
    pub covariates: Vec<String>,
    /// Orden máximo de las interacciones entre factores: 1 (ninguna), 2 o 3.
    #[serde(default = "default_order")]
    pub order: usize,
    /// Permite que la pendiente de cada covariable cambie con los factores fijos.
    #[serde(default)]
    pub slopes: bool,
    /// Efectos que se excluyen, como `maquina:turno`.
    #[serde(default)]
    pub excluded: Vec<String>,
    #[serde(default = "default_alpha")]
    pub alpha: f64,
}

struct Factor {
    name: String,
    levels: Vec<String>,
    codes: Vec<usize>,
    /// Factors it is nested in, with the ones those are nested in.
    parents: Vec<usize>,
    random: bool,
    /// For each cell of the parents, the levels found inside.
    inside: BTreeMap<Vec<usize>, Vec<usize>>,
}

#[derive(Debug, Clone, PartialEq, Default)]
struct Term {
    factors: Vec<usize>,
    covariates: Vec<usize>,
}

struct Data {
    y: Vec<f64>,
    rows: Vec<usize>,
    factors: Vec<Factor>,
    covariates: Vec<(String, Vec<f64>, f64)>,
}

impl Data {
    fn read(t: &Table, p: &GeneralParams) -> Result<Self> {
        let unknown = |n: &str| StatError::invalid(tf!("«{}» no está entre los factores elegidos.", n));
        let index = |n: &str| p.factors.iter().position(|f| f == n.trim()).ok_or_else(|| unknown(n.trim()));
        for (i, c) in p.factors.iter().chain(&p.covariates).enumerate() {
            if *c == p.response || p.factors.iter().chain(&p.covariates).skip(i + 1).any(|d| d == c) {
                return Err(StatError::invalid(tf!("La columna «{}» aparece dos veces en el modelo.", c)));
            }
        }
        let mut parents = vec![vec![]; p.factors.len()];
        for n in &p.nested {
            let bad = || StatError::invalid(tf!("No se entiende el anidamiento «{}»: escríbelo como lote(proveedor).", n));
            let (inner, outer) = n.trim().strip_suffix(')').and_then(|n| n.rsplit_once('(')).ok_or_else(bad)?;
            let k = index(inner)?;
            for o in outer.split([',', ';']) {
                parents[k].push(index(o)?);
            }
        }
        // Those of the parents too.
        for _ in 0..p.factors.len() {
            for k in 0..parents.len() {
                let more: Vec<usize> = parents[k].iter().flat_map(|o: &usize| parents[*o].clone()).collect();
                parents[k].extend(more);
                parents[k].sort_unstable();
                parents[k].dedup();
                if parents[k].contains(&k) {
                    return Err(StatError::invalid(tf!("«{}» está anidado en sí mismo.", p.factors[k])));
                }
            }
        }
        for r in &p.random {
            index(r)?;
        }
        let y = t.numeric(&p.response)?;
        let raw = p.factors.iter().map(|f| t.factor(f)).collect::<Result<Vec<_>>>()?;
        let covariates = p.covariates.iter().map(|c| t.numeric(c)).collect::<Result<Vec<_>>>()?;
        let rows: Vec<usize> = (0..y.len()).filter(|i| y[*i].is_finite() && raw.iter().all(|f| f.codes[*i].is_some()) && covariates.iter().all(|c| c[*i].is_finite())).collect();
        if rows.len() < 3 {
            return Err(StatError::insufficient(t!("el modelo"), 3, rows.len()));
        }
        let mut factors = Vec::new();
        for (k, f) in raw.iter().enumerate() {
            let used: Vec<usize> = (0..f.levels.len()).filter(|l| rows.iter().any(|i| f.codes[*i] == Some(*l))).collect();
            if used.len() < 2 {
                return Err(StatError::invalid(tf!("El factor «{}» necesita al menos dos niveles con datos.", p.factors[k])));
            }
            if used.len() > 300 {
                return Err(StatError::invalid(tf!("El factor «{}» tiene más de 300 niveles: si es numérico, úsalo como covariable.", p.factors[k])));
            }
            factors.push(Factor {
                name: p.factors[k].clone(),
                levels: used.iter().map(|l| f.levels[*l].clone()).collect(),
                codes: rows.iter().map(|i| used.iter().position(|u| Some(*u) == f.codes[*i]).unwrap_or(0)).collect(),
                random: p.random.contains(&p.factors[k]),
                parents: std::mem::take(&mut parents[k]),
                inside: BTreeMap::new(),
            });
        }
        for k in 0..factors.len() {
            let mut inside: BTreeMap<Vec<usize>, Vec<usize>> = BTreeMap::new();
            for i in 0..rows.len() {
                let cell = factors[k].parents.iter().map(|q| factors[*q].codes[i]).collect();
                let l = inside.entry(cell).or_default();
                if let Err(at) = l.binary_search(&factors[k].codes[i]) {
                    l.insert(at, factors[k].codes[i]);
                }
            }
            factors[k].inside = inside;
            // What hangs from a random factor is random as well.
            factors[k].random |= factors[k].parents.iter().any(|q| p.random.contains(&factors[*q].name));
        }
        let covariates = p.covariates.iter().zip(covariates).map(|(n, c)| { let v: Vec<f64> = rows.iter().map(|i| c[*i]).collect(); let m = mean(&v); (n.clone(), v, m) }).collect();
        Ok(Self { y: rows.iter().map(|i| y[*i]).collect(), rows, factors, covariates })
    }

    fn name(&self, t: &Term) -> String {
        let f = t.factors.iter().map(|k| {
            let f = &self.factors[*k];
            if f.parents.is_empty() { f.name.clone() } else { format!("{}({})", f.name, f.parents.iter().map(|q| self.factors[*q].name.as_str()).collect::<Vec<_>>().join(", ")) }
        });
        t.covariates.iter().map(|c| self.covariates[*c].0.clone()).chain(f).collect::<Vec<_>>().join(":")
    }

    fn random(&self, t: &Term) -> bool {
        t.covariates.is_empty() && t.factors.iter().any(|f| self.factors[*f].random)
    }

    /// Factors of the term and the ones they are nested in.
    fn cell(&self, t: &Term) -> Vec<usize> {
        let mut c: Vec<usize> = t.factors.iter().flat_map(|f| self.factors[*f].parents.iter().copied().chain([*f])).collect();
        c.sort_unstable();
        c.dedup();
        c
    }

    fn terms(&self, order: usize, slopes: bool, excluded: &[String]) -> Result<Vec<Term>> {
        let k = self.factors.len();
        let mut all: Vec<Term> = (0..self.covariates.len()).map(|c| Term { covariates: vec![c], factors: vec![] }).collect();
        let mut sets: Vec<Vec<usize>> = (1u32..1 << k).map(|m| (0..k).filter(|f| m >> f & 1 == 1).collect::<Vec<_>>()).filter(|s| s.len() <= order && s.iter().all(|f| s.iter().all(|g| !self.factors[*f].parents.contains(g)))).collect();
        sets.sort_by_key(|s| (s.len(), s.clone()));
        all.extend(sets.into_iter().map(|factors| Term { factors, covariates: vec![] }));
        if slopes {
            for c in 0..self.covariates.len() {
                all.extend((0..k).filter(|f| !self.factors[*f].random).map(|f| Term { covariates: vec![c], factors: vec![f] }));
            }
        }
        for e in excluded.iter().map(|e| e.trim()).filter(|e| !e.is_empty()) {
            let mut parts: Vec<&str> = e.split([':', '*']).map(str::trim).collect();
            parts.sort_unstable();
            let same = |t: &Term| {
                let plain = |full: bool| {
                    let mut n: Vec<String> = t.covariates.iter().map(|c| self.covariates[*c].0.clone()).chain(t.factors.iter().map(|f| if full { self.name(&Term { factors: vec![*f], covariates: vec![] }) } else { self.factors[*f].name.clone() })).collect();
                    n.sort();
                    n
                };
                plain(true) == parts || plain(false) == parts
            };
            let before = all.len();
            all.retain(|t| !same(t));
            if all.len() == before {
                return Err(StatError::invalid(tf!("El efecto «{}» no está en el modelo.", e)));
            }
        }
        if all.is_empty() {
            return Err(StatError::invalid(t!("El modelo no tiene ningún efecto.")));
        }
        Ok(all)
    }

    /// Sum-to-zero columns of a factor; zeros when a level is not given,
    /// which is the average of its levels.
    fn code(&self, k: usize, at: &[Option<usize>]) -> Vec<f64> {
        let f = &self.factors[k];
        let cell: Option<Vec<usize>> = f.parents.iter().map(|q| at[*q]).collect();
        let mut out = Vec::new();
        for (c, levels) in &f.inside {
            let here = if cell.as_ref() == Some(c) { at[k].and_then(|l| levels.binary_search(&l).ok()) } else { None };
            let last = levels.len() - 1;
            out.extend((0..last).map(|j| match here {
                Some(l) if l == last => -1.0,
                Some(l) if l == j => 1.0,
                _ => 0.0,
            }));
        }
        out
    }

    fn row(&self, terms: &[Term], at: &[Option<usize>], x: &[f64]) -> Vec<f64> {
        let codes: Vec<Vec<f64>> = (0..self.factors.len()).map(|k| self.code(k, at)).collect();
        let mut out = vec![1.0];
        for t in terms {
            let start = vec![t.covariates.iter().map(|c| x[*c] - self.covariates[*c].2).product::<f64>()];
            out.extend(t.factors.iter().fold(start, |acc, f| acc.iter().flat_map(|a| codes[*f].iter().map(move |c| a * c)).collect()));
        }
        out
    }
}

struct Effect {
    ss: f64,
    df: f64,
    ms: f64,
    /// Part of every random component in its expected mean square.
    ems: Vec<f64>,
    error: f64,
    error_df: f64,
    /// Mean squares that make its error.
    from: Vec<(usize, f64)>,
    f: f64,
    p: f64,
}

struct Fit {
    terms: Vec<Term>,
    keep: Vec<usize>,
    owner: Vec<Option<usize>>,
    beta: Vec<f64>,
    inv: Mat<f64>,
    fitted: Vec<f64>,
    leverage: Vec<f64>,
    sse: f64,
    df: f64,
    effects: Vec<Effect>,
    /// Random terms and their variances, which can come out negative.
    components: Vec<(usize, f64)>,
    dropped: usize,
}

impl Fit {
    fn new(d: &Data, terms: Vec<Term>) -> Result<Self> {
        const CONTEXT: &str = t!("el modelo lineal general");
        let n = d.y.len();
        let widths: Vec<usize> = {
            let one = |k: usize| d.factors[k].inside.values().map(|l| l.len() - 1).sum::<usize>();
            terms.iter().map(|t| t.factors.iter().map(|f| one(*f)).product()).collect()
        };
        if widths.iter().sum::<usize>() > 600 {
            return Err(StatError::invalid(t!("El modelo tendría más de 600 coeficientes; reduce los niveles o el orden de las interacciones.")));
        }
        let owner: Vec<Option<usize>> = std::iter::once(None).chain(widths.iter().enumerate().flat_map(|(t, w)| std::iter::repeat_n(Some(t), *w))).collect();
        let rows: Vec<Vec<f64>> = (0..n)
            .map(|i| {
                let at: Vec<Option<usize>> = d.factors.iter().map(|f| Some(f.codes[i])).collect();
                let x: Vec<f64> = d.covariates.iter().map(|c| c.1[i]).collect();
                d.row(&terms, &at, &x)
            })
            .collect();
        // Gram-Schmidt drops the columns that empty cells leave without information.
        let mut basis: Vec<Vec<f64>> = Vec::new();
        let mut keep = Vec::new();
        for j in 0..owner.len() {
            let mut v: Vec<f64> = rows.iter().map(|r| r[j]).collect();
            let size: f64 = v.iter().map(|x| x * x).sum::<f64>();
            for _ in 0..2 {
                for b in &basis {
                    let c: f64 = b.iter().zip(&v).map(|(a, b)| a * b).sum();
                    v.iter_mut().zip(b).for_each(|(v, b)| *v -= c * b);
                }
            }
            let left: f64 = v.iter().map(|x| x * x).sum::<f64>();
            if size > 0.0 && left > 1e-9 * size {
                let s = left.sqrt();
                basis.push(v.into_iter().map(|x| x / s).collect());
                keep.push(j);
            }
        }
        let p = keep.len();
        let df = n as f64 - p as f64;
        let x = |i: usize, j: usize| rows[i][keep[j]];
        let gram = Mat::from_fn(p, p, |a, b| (0..n).map(|i| x(i, a) * x(i, b)).sum::<f64>());
        let inv = inverse_spd(gram.as_ref(), CONTEXT)?;
        // Rows of (X'X)^-1 X'.
        let b: Vec<Vec<f64>> = (0..p).map(|a| (0..n).map(|i| (0..p).map(|c| inv[(a, c)] * x(i, c)).sum()).collect()).collect();
        let beta: Vec<f64> = b.iter().map(|r| r.iter().zip(&d.y).map(|(a, y)| a * y).sum()).collect();
        let fitted: Vec<f64> = (0..n).map(|i| (0..p).map(|j| x(i, j) * beta[j]).sum()).collect();
        let leverage: Vec<f64> = (0..n).map(|i| (0..p).map(|j| x(i, j) * b[j][i]).sum()).collect();
        let sse: f64 = d.y.iter().zip(&fitted).map(|(y, f)| (y - f).powi(2)).sum();
        let owner: Vec<Option<usize>> = keep.iter().map(|j| owner[*j]).collect();
        let mut fit = Self { terms, dropped: rows[0].len() - p, keep, owner, beta, inv, fitted, leverage, sse, df, effects: vec![], components: vec![] };
        if df > 0.0 {
            fit.test(d, &b)?;
        }
        Ok(fit)
    }

    fn test(&mut self, d: &Data, b: &[Vec<f64>]) -> Result<()> {
        const CONTEXT: &str = t!("el modelo lineal general");
        let n = d.y.len();
        let mse = self.sse / self.df;
        let random: Vec<usize> = (0..self.terms.len()).filter(|t| d.random(&self.terms[*t]) && self.owner.contains(&Some(*t))).collect();
        // Cell of every row for each random term.
        let cells: Vec<Vec<usize>> = random
            .iter()
            .map(|t| {
                let c = d.cell(&self.terms[*t]);
                let mut seen: BTreeMap<Vec<usize>, usize> = BTreeMap::new();
                (0..n)
                    .map(|i| {
                        let next = seen.len();
                        *seen.entry(c.iter().map(|f| d.factors[*f].codes[i]).collect()).or_insert(next)
                    })
                    .collect()
            })
            .collect();
        for t in 0..self.terms.len() {
            let cols: Vec<usize> = (0..self.owner.len()).filter(|j| self.owner[*j] == Some(t)).collect();
            let k = cols.len();
            if k == 0 {
                self.effects.push(Effect { ss: 0.0, df: 0.0, ms: f64::NAN, ems: vec![], error: f64::NAN, error_df: f64::NAN, from: vec![], f: f64::NAN, p: f64::NAN });
                continue;
            }
            let v = Mat::from_fn(k, k, |i, j| self.inv[(cols[i], cols[j])]);
            let w = inverse_spd(v.as_ref(), CONTEXT)?;
            let form = |g: &[f64]| (0..k).map(|i| (0..k).map(|j| g[i] * w[(i, j)] * g[j]).sum::<f64>()).sum::<f64>();
            let ss = form(&cols.iter().map(|c| self.beta[*c]).collect::<Vec<_>>());
            let ems = cells
                .iter()
                .map(|cell| {
                    let m = cell.iter().max().map_or(0, |m| m + 1);
                    let mut g = vec![vec![0.0; k]; m];
                    for (a, c) in cols.iter().enumerate() {
                        for i in 0..n {
                            g[cell[i]][a] += b[*c][i];
                        }
                    }
                    g.iter().map(|g| form(g)).sum::<f64>() / k as f64
                })
                .map(|c| if c.abs() < 1e-9 { 0.0 } else { c })
                .collect();
            self.effects.push(Effect { ss, df: k as f64, ms: ss / k as f64, ems, error: mse, error_df: self.df, from: vec![], f: f64::NAN, p: f64::NAN });
        }
        let r = random.len();
        let c = Mat::from_fn(r, r, |i, j| self.effects[random[i]].ems[j]);
        if r > 0 {
            let ms = Mat::from_fn(r, 1, |i, _| self.effects[random[i]].ms - mse);
            let v = solve(c.as_ref(), ms.as_ref(), CONTEXT)?;
            self.components = (0..r).map(|i| (random[i], v[(i, 0)])).collect();
        }
        for t in 0..self.terms.len() {
            if self.effects[t].df == 0.0 {
                continue;
            }
            let target: Vec<f64> = (0..r).map(|i| if random[i] == t { 0.0 } else { self.effects[t].ems[i] }).collect();
            if target.iter().any(|x| *x != 0.0) {
                let ct = Mat::from_fn(r, r, |i, j| c[(j, i)]);
                let w = solve(ct.as_ref(), Mat::from_fn(r, 1, |i, _| target[i]).as_ref(), CONTEXT)?;
                let mut from: Vec<(usize, f64)> = (0..r).map(|i| (random[i], w[(i, 0)])).filter(|w| w.1.abs() > 1e-9).collect();
                let rest = 1.0 - from.iter().map(|w| w.1).sum::<f64>();
                let parts = |f: &dyn Fn(f64, f64, f64) -> f64| from.iter().map(|(k, w)| f(*w, self.effects[*k].ms, self.effects[*k].df)).sum::<f64>() + if rest.abs() > 1e-9 { f(rest, mse, self.df) } else { 0.0 };
                let error = parts(&|w, m, _| w * m);
                // Satterthwaite's degrees of freedom.
                let df = error * error / parts(&|w, m, d| (w * m).powi(2) / d);
                if rest.abs() > 1e-9 {
                    from.push((usize::MAX, rest));
                }
                (self.effects[t].error, self.effects[t].error_df, self.effects[t].from) = (error, df, from);
            }
            let e = &mut self.effects[t];
            if e.error > 0.0 {
                e.f = e.ms / e.error;
                e.p = f_sf(e.f, e.df, e.error_df);
            }
        }
        Ok(())
    }

    /// Mean at a chosen point and its variance factor.
    fn at(&self, l: &[f64]) -> (f64, f64) {
        let l: Vec<f64> = self.keep.iter().map(|j| l[*j]).collect();
        let v = (0..l.len()).filter(|a| l[*a] != 0.0).map(|a| (0..l.len()).map(|b| l[a] * self.inv[(a, b)] * l[b]).sum::<f64>()).sum::<f64>();
        (l.iter().zip(&self.beta).map(|(a, b)| a * b).sum(), v.max(0.0))
    }
}

/// Epsilon corrections of a factor measured inside every subject.
struct Sphericity {
    subject: usize,
    within: usize,
    greenhouse: f64,
    huynh: f64,
    mauchly: Option<(f64, f64, f64)>,
}

fn sphericity(d: &Data) -> Result<Option<Sphericity>> {
    let random: Vec<usize> = (0..d.factors.len()).filter(|k| d.factors[*k].random).collect();
    let [s] = random[..] else { return Ok(None) };
    let n = d.y.len();
    let mut home = d.factors[s].parents.clone();
    home.push(s);
    let key = |i: usize, f: &[usize]| f.iter().map(|k| d.factors[*k].codes[i]).collect::<Vec<_>>();
    // Fixed factors that change inside the same subject.
    let within: Vec<usize> = (0..d.factors.len())
        .filter(|k| !home.contains(k))
        .filter(|k| {
            let mut first: BTreeMap<Vec<usize>, usize> = BTreeMap::new();
            (0..n).any(|i| *first.entry(key(i, &home)).or_insert(d.factors[*k].codes[i]) != d.factors[*k].codes[i])
        })
        .collect();
    let [w] = within[..] else { return Ok(None) };
    let k = d.factors[w].levels.len();
    if k < 3 {
        return Ok(None);
    }
    let mut subjects: BTreeMap<Vec<usize>, Vec<Vec<f64>>> = BTreeMap::new();
    let mut group: BTreeMap<Vec<usize>, Vec<usize>> = BTreeMap::new();
    let between: Vec<usize> = (0..d.factors.len()).filter(|f| *f != s && *f != w).collect();
    for i in 0..n {
        subjects.entry(key(i, &home)).or_insert_with(|| vec![vec![]; k])[d.factors[w].codes[i]].push(d.y[i]);
        group.entry(key(i, &home)).or_insert_with(|| key(i, &between));
    }
    if subjects.values().any(|m| m.iter().any(Vec::is_empty)) {
        return Ok(None);
    }
    let table: Vec<(&Vec<usize>, Vec<f64>)> = subjects.iter().map(|(s, m)| (&group[s], m.iter().map(|v| mean(v)).collect())).collect();
    let mut groups: Vec<&Vec<usize>> = table.iter().map(|t| t.0).collect();
    groups.sort();
    groups.dedup();
    let df = table.len() as f64 - groups.len() as f64;
    if df < 2.0 {
        return Ok(None);
    }
    let centered: Vec<Vec<f64>> = table
        .iter()
        .map(|(g, m)| {
            let mates: Vec<&Vec<f64>> = table.iter().filter(|t| t.0 == *g).map(|t| &t.1).collect();
            (0..k).map(|j| m[j] - mates.iter().map(|m| m[j]).sum::<f64>() / mates.len() as f64).collect()
        })
        .collect();
    let cov = Mat::from_fn(k, k, |a, b| centered.iter().map(|r| r[a] * r[b]).sum::<f64>() / df);
    // Centring both ways leaves the k - 1 contrasts and a zero.
    let c = Mat::from_fn(k, k, |i, j| f64::from(u8::from(i == j)) - 1.0 / k as f64);
    let m = &c * &cov * &c;
    let e = eigen_symmetric(m.as_ref())?.0;
    let e = &e[1..];
    let (sum, squares) = (e.iter().sum::<f64>(), e.iter().map(|v| v * v).sum::<f64>());
    if sum <= 0.0 {
        return Ok(None);
    }
    let q = k as f64 - 1.0;
    let greenhouse = sum * sum / (q * squares);
    let total = table.len() as f64;
    let huynh = ((total * q * greenhouse - 2.0) / (q * (df - q * greenhouse))).clamp(greenhouse, 1.0);
    let product: f64 = e.iter().map(|v| v.max(0.0)).product();
    let mauchly = (df >= q && product > 0.0).then(|| {
        let w = product / (sum / q).powf(q);
        let chi = -(df - (2.0 * q * q + q + 2.0) / (6.0 * q)) * w.ln();
        (w, chi, chi2_sf(chi, q * (q + 1.0) / 2.0 - 1.0))
    });
    Ok(Some(Sphericity { subject: s, within: w, greenhouse, huynh, mauchly }))
}

pub fn general(t: &Table, p: &GeneralParams, ctx: &RunContext) -> Result<AnalysisResult> {
    check_alpha(p.alpha)?;
    if p.factors.is_empty() && p.covariates.is_empty() {
        return Err(StatError::invalid(t!("Elige al menos un factor o una covariable.")));
    }
    if p.factors.len() > 8 {
        return Err(StatError::invalid(t!("El modelo admite hasta 8 factores.")));
    }
    if !(1..=3).contains(&p.order) {
        return Err(StatError::invalid(t!("El orden de las interacciones debe ser 1, 2 o 3.")));
    }
    let d = Data::read(t, p)?;
    let mut terms = d.terms(p.order, p.slopes, &p.excluded)?;
    let mut f = Fit::new(&d, terms.clone())?;
    // With one observation per cell the highest random interaction is the error itself.
    let mut absorbed = None;
    while f.df < 1.0 {
        let last = terms.iter().rposition(|t| d.random(t) && !t.factors.is_empty() && terms.len() > 1).ok_or_else(|| StatError::invalid(t!("El modelo tiene tantos coeficientes como datos: quita interacciones o factores.")))?;
        absorbed = Some(d.name(&terms.remove(last)));
        ctx.check()?;
        f = Fit::new(&d, terms.clone())?;
    }
    if f.sse <= 1e-24 * d.y.iter().map(|y| y * y).sum::<f64>() {
        return Err(StatError::invalid(t!("El modelo reproduce los datos sin error: no queda variación con la que contrastar.")));
    }
    ctx.check()?;
    let n = d.y.len();
    let my = mean(&d.y);
    let sst: f64 = d.y.iter().map(|y| (y - my).powi(2)).sum();
    let mse = f.sse / f.df;
    let r2 = 1.0 - f.sse / sst;
    let names: Vec<String> = f.terms.iter().map(|t| d.name(t)).collect();
    let mut out = AnalysisResult::new(Module::Models, tf!("Modelo lineal general · {}", p.response));
    out.subtitle = names.join(" + ");
    out.metrics = vec![
        Metric::new("r2", "R²", r2),
        Metric::new("adj_r2", t!("R² ajustado"), 1.0 - mse / (sst / (n as f64 - 1.0))),
        Metric::new("sigma", t!("Desv. típica residual"), mse.sqrt()),
        Metric::new("effects", t!("Efectos en el modelo"), f.terms.len()).format(Nf::Integer),
        Metric::new("df_residual", t!("gl residuales"), f.df).format(Nf::Integer),
        Metric::new("n", t!("Observaciones"), n).format(Nf::Integer),
    ];
    let source = |k: usize| if k == usize::MAX { t!("Residuo") } else { names[k].as_str() };
    let error_name = |e: &Effect| {
        if e.from.is_empty() {
            return t!("Residuo").to_string();
        }
        e.from.iter().map(|(k, w)| if (w - 1.0).abs() < 1e-6 { source(*k).to_string() } else { format!("{}·{}", num(*w, 3), source(*k)) }).collect::<Vec<_>>().join(" + ")
    };
    let mut a = ResultTable::new("anova", t!("Análisis de la varianza (tipo III)"), &[(t!("Fuente"), Nf::Auto), (t!("Tipo"), Nf::Auto), (t!("Suma de cuadrados"), Nf::Auto), (t!("gl"), Nf::Integer), (t!("Cuadrado medio"), Nf::Auto), ("F", Nf::Auto), (t!("Valor p"), Nf::PValue), (t!("Error con el que se contrasta"), Nf::Auto), (t!("gl del error"), Nf::Auto)]);
    for (k, e) in f.effects.iter().enumerate() {
        let kind = if d.random(&f.terms[k]) { t!("Aleatorio") } else if f.terms[k].covariates.is_empty() { t!("Fijo") } else { t!("Covariable") };
        a.push(vec![names[k].as_str().into(), kind.into(), e.ss.into(), e.df.into(), e.ms.into(), e.f.into(), e.p.into(), error_name(e).into(), e.error_df.into()]);
    }
    a.push(vec![t!("Residuo").into(), "".into(), f.sse.into(), f.df.into(), mse.into(), Cell::Null, Cell::Null, "".into(), Cell::Null]);
    a.push(vec![t!("Total").into(), "".into(), sst.into(), (n - 1).into(), Cell::Null, Cell::Null, Cell::Null, "".into(), Cell::Null]);
    a.strong.push(a.rows.len() - 1);
    out.tables.push(a);

    if !f.components.is_empty() {
        let shown: Vec<(&str, f64)> = f.components.iter().map(|(k, v)| (names[*k].as_str(), *v)).chain([(t!("Residuo"), mse)]).collect();
        let total: f64 = shown.iter().map(|s| s.1.max(0.0)).sum();
        let mut c = ResultTable::new("components", t!("Componentes de la varianza"), &[(t!("Fuente"), Nf::Auto), (t!("Varianza"), Nf::Auto), (t!("Desviación típica"), Nf::Auto), (t!("% de la varianza"), Nf::Percent)]);
        for (name, v) in &shown {
            c.push(vec![(*name).into(), (*v).into(), v.max(0.0).sqrt().into(), (v.max(0.0) / total).into()]);
        }
        out.tables.push(c);
        out.charts.push(Chart::new("components", t!("Reparto de la varianza aleatoria"), ChartData::Pie { categories: shown.iter().map(|s| s.0.to_string()).collect(), values: shown.iter().map(|s| s.1.max(0.0)).collect() }));
        let mut m = ResultTable::new("ems", t!("Cuadrados medios esperados"), &[(t!("Fuente"), Nf::Auto), (t!("Valor esperado"), Nf::Auto)]).section(Section::Diagnostics);
        for (k, e) in f.effects.iter().enumerate().filter(|e| e.1.df > 0.0) {
            let mut text = "σ²".to_string();
            for (c, (r, _)) in e.ems.iter().zip(&f.components) {
                if *c != 0.0 {
                    text += &format!(" + {}·σ²({})", num(*c, if (c - c.round()).abs() < 1e-6 { 0 } else { 3 }), names[*r]);
                }
            }
            if !d.random(&f.terms[k]) {
                text += &format!(" + Q({})", names[k]);
            }
            m.push(vec![names[k].as_str().into(), text.into()]);
        }
        out.tables.push(m);
        let (name, share) = shown.iter().map(|s| (s.0, s.1.max(0.0) / total)).fold(("", -1.0), |a, b| if b.1 > a.1 { b } else { a });
        out.interpretation.push(tf!("La mayor parte de la variación aleatoria viene de {} ({}).", name, pct(share, 1)));
        let negative: Vec<&str> = shown.iter().filter(|s| s.1 < 0.0).map(|s| s.0).collect();
        if !negative.is_empty() {
            out.interpretation.push(tf!("La varianza estimada de {} sale negativa, lo que equivale a cero.", negative.join(", ")));
        }
    }

    let covariate_means: Vec<f64> = d.covariates.iter().map(|c| c.2).collect();
    if !d.covariates.is_empty() {
        let mut c = ResultTable::new("slopes", t!("Pendientes de las covariables"), &[(t!("Covariable"), Nf::Auto), (t!("Media"), Nf::Auto), (t!("Pendiente"), Nf::Auto), (t!("Error est."), Nf::Auto), ("t", Nf::Auto), (t!("Valor p"), Nf::PValue)]);
        for (k, term) in f.terms.iter().enumerate().filter(|t| t.1.factors.is_empty() && t.1.covariates.len() == 1) {
            let Some(j) = f.owner.iter().position(|o| *o == Some(k)) else { continue };
            let e = &f.effects[k];
            let se = (e.error * f.inv[(j, j)]).sqrt();
            let v = &d.covariates[term.covariates[0]];
            c.push(vec![v.0.as_str().into(), v.2.into(), f.beta[j].into(), se.into(), (f.beta[j] / se).into(), t_two_sided(f.beta[j] / se, e.error_df).into()]);
        }
        out.tables.push(c);
    }

    // Adjusted means of the fixed effects.
    let level = pct(1.0 - p.alpha, 0);
    let mut table = ResultTable::new("means", t!("Medias ajustadas"), &[(t!("Efecto"), Nf::Auto), (t!("Nivel"), Nf::Auto), (t!("Casos"), Nf::Integer), (t!("Media observada"), Nf::Auto), (t!("Media ajustada"), Nf::Auto), (t!("Error est."), Nf::Auto), (&tf!("IC {} inf.", level), Nf::Auto), (&tf!("IC {} sup.", level), Nf::Auto)]);
    let mut pairs = ResultTable::new("pairs", t!("Comparaciones por pares (Tukey)"), &[(t!("Factor"), Nf::Auto), (t!("Diferencia"), Nf::Auto), (t!("Estimación"), Nf::Auto), (t!("Error est."), Nf::Auto), (t!("Valor p"), Nf::PValue)]);
    for (k, term) in f.terms.iter().enumerate() {
        let e = &f.effects[k];
        let fixed = !term.factors.is_empty() && term.covariates.is_empty() && !d.random(term) && term.factors.iter().all(|f| d.factors[*f].parents.is_empty());
        if !fixed || term.factors.len() > 2 || e.error <= 0.0 || e.error.is_nan() {
            continue;
        }
        let q = t_quantile(1.0 - p.alpha / 2.0, e.error_df);
        let a = &d.factors[term.factors[0]];
        let b = term.factors.get(1).map(|k| &d.factors[*k]);
        let (rows, cols) = (a.levels.len(), b.map_or(1, |b| b.levels.len()));
        let mut lines = vec![];
        let mut series: Vec<MeanSeries> = (0..cols).map(|j| MeanSeries { name: b.map_or_else(|| names[k].clone(), |b| b.levels[j].clone()), mean: vec![], low: vec![], high: vec![] }).collect();
        for i in 0..rows {
            for j in 0..cols {
                let seen: Vec<f64> = (0..n).filter(|r| a.codes[*r] == i && b.is_none_or(|b| b.codes[*r] == j)).map(|r| d.y[r]).collect();
                let mut at = vec![None; d.factors.len()];
                at[term.factors[0]] = Some(i);
                if b.is_some() {
                    at[term.factors[1]] = Some(j);
                }
                let l = d.row(&f.terms, &at, &covariate_means);
                let (m, v) = f.at(&l);
                let se = (v * e.error).sqrt();
                let name = b.map_or_else(|| a.levels[i].clone(), |b| format!("{} · {}", a.levels[i], b.levels[j]));
                // Without data in the cell there is nothing to estimate.
                let (m, se) = if seen.is_empty() { (f64::NAN, f64::NAN) } else { (m, se) };
                table.push(vec![names[k].as_str().into(), name.as_str().into(), seen.len().into(), if seen.is_empty() { Cell::Null } else { mean(&seen).into() }, m.into(), se.into(), (m - q * se).into(), (m + q * se).into()]);
                series[j].mean.push(m);
                series[j].low.push(m - q * se);
                series[j].high.push(m + q * se);
                lines.push((name, l));
            }
        }
        if b.is_none() && lines.len() <= 20 {
            for x in 0..lines.len() {
                for y in x + 1..lines.len() {
                    let l: Vec<f64> = lines[x].1.iter().zip(&lines[y].1).map(|(a, b)| a - b).collect();
                    let (m, v) = f.at(&l);
                    let se = (v * e.error).sqrt();
                    pairs.push(vec![names[k].as_str().into(), format!("{} - {}", lines[x].0, lines[y].0).into(), m.into(), se.into(), studentized_range_sf(m.abs() / se * std::f64::consts::SQRT_2, rows, e.error_df).into()]);
                }
            }
        }
        if cols <= 12 && rows <= 60 && out.charts.len() < 14 {
            out.charts.push(Chart::new(&format!("means_{k}"), tf!("Medias ajustadas de {} con su intervalo", names[k]), ChartData::Means { categories: a.levels.clone(), series, legend: b.map_or(String::new(), |b| b.name.clone()) }).labels(&a.name, &p.response));
        }
    }
    if !table.rows.is_empty() {
        out.tables.push(table);
    }
    if !pairs.rows.is_empty() {
        out.tables.push(pairs);
    }

    // Lines of the covariate for every level of the first fixed factor.
    if let (Some(c), Some(g)) = (d.covariates.first(), (0..d.factors.len()).find(|k| !d.factors[*k].random && d.factors[*k].parents.is_empty() && d.factors[*k].levels.len() <= 8)) {
        let (mut points, mut lines) = (vec![], vec![]);
        for (l, name) in d.factors[g].levels.iter().enumerate() {
            let (x, y): (Vec<f64>, Vec<f64>) = (0..n).filter(|i| d.factors[g].codes[*i] == l).map(|i| (c.1[i], d.y[i])).unzip();
            let ends = x.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| (a.min(*v), b.max(*v)));
            let mut at = vec![None; d.factors.len()];
            at[g] = Some(l);
            let value = |x: f64| {
                let mut v = covariate_means.clone();
                v[0] = x;
                f.at(&d.row(&f.terms, &at, &v)).0
            };
            lines.push(LineSeries::new(name, &[ends.0, ends.1], &[value(ends.0), value(ends.1)]));
            points.push(PointSet::new(name, &x, &y));
        }
        out.charts.push(Chart::new("ancova", tf!("Efecto de {} en cada nivel de {}", c.0, d.factors[g].name), scatter(points, lines, vec![], vec![])).labels(&c.0, &p.response));
    }
    let e: Vec<f64> = d.y.iter().zip(&f.fitted).map(|(y, f)| y - f).collect();
    let r: Vec<f64> = e.iter().zip(&f.leverage).map(|(e, h)| if *h > 1.0 - 1e-9 { 0.0 } else { e / (mse * (1.0 - h)).sqrt() }).collect();
    residual_charts(&mut out, &f.fitted, &e, &r);

    if let Ok((test, x)) = recommended(&r) {
        let ok = x.p_value >= 0.05;
        let mut c = check("normality", t!("Normalidad de los residuos"), if ok { Status::Ok } else { Status::Warn }, tf!("{}: {}. {}", test, p_value(x.p_value), if ok { t!("Los residuos son compatibles con una normal.") } else { t!("Los residuos se apartan de la normal: los intervalos son aproximados.") }));
        (c.statistic, c.p_value) = (Some(x.statistic), Some(x.p_value));
        out.assumptions.push(c);
    }
    // Levene's test over the levels of the fixed factors.
    let fixed: Vec<usize> = (0..d.factors.len()).filter(|k| !d.factors[*k].random).collect();
    if !fixed.is_empty() {
        let mut groups: BTreeMap<Vec<usize>, Vec<f64>> = BTreeMap::new();
        (0..n).for_each(|i| groups.entry(fixed.iter().map(|k| d.factors[*k].codes[i]).collect()).or_default().push(e[i]));
        let groups: Vec<(String, Vec<f64>)> = groups.into_values().filter(|g| g.len() > 2).map(|g| (String::new(), g)).collect();
        if groups.len() > 1 {
            if let Ok((stat, q)) = stataxis_stats::means::levene(&groups, true) {
                let ok = q >= 0.05;
                let mut c = check("homoscedasticity", t!("Igualdad de varianzas"), if ok { Status::Ok } else { Status::Warn }, if ok { tf!("Las varianzas de los grupos son compatibles ({}).", p_value(q)) } else { tf!("Las varianzas de los grupos difieren ({}).", p_value(q)) });
                (c.statistic, c.p_value) = (Some(stat), Some(q));
                out.assumptions.push(c);
            }
        }
    }
    if !d.covariates.is_empty() && !p.slopes && !fixed.is_empty() {
        // Extra sum of squares of letting the slopes change.
        let more = [&f.terms[..], &(0..d.covariates.len()).flat_map(|c| fixed.iter().map(move |k| Term { covariates: vec![c], factors: vec![*k] })).collect::<Vec<_>>()].concat();
        if let Ok(g) = Fit::new(&d, more) {
            let extra = f.df - g.df;
            if g.df > 0.0 && extra > 0.0 && g.sse > 0.0 {
                let stat = ((f.sse - g.sse).max(0.0) / extra) / (g.sse / g.df);
                let q = f_sf(stat, extra, g.df);
                let ok = q >= 0.05;
                let mut c = check("parallel", t!("Pendientes paralelas"), if ok { Status::Ok } else { Status::Violated }, if ok { tf!("La pendiente de las covariables es compatible con ser la misma en todos los grupos ({}).", p_value(q)) } else { tf!("La pendiente cambia de un grupo a otro ({}): las medias ajustadas dependen del valor de la covariable.", p_value(q)) });
                (c.statistic, c.p_value) = (Some(stat), Some(q));
                if !ok {
                    c.action = action(t!("Permitir pendientes distintas"), "models.general", json!({ "slopes": true }));
                }
                out.assumptions.push(c);
            }
        }
    }
    if let Some(s) = sphericity(&d)? {
        let w = &d.factors[s.within].name;
        let mut c = ResultTable::new("sphericity", t!("Medidas repetidas: corrección por falta de esfericidad"), &[(t!("Efecto"), Nf::Auto), ("F", Nf::Auto), (t!("p sin corregir"), Nf::PValue), (t!("p Greenhouse-Geisser"), Nf::PValue), (t!("p Huynh-Feldt"), Nf::PValue)]);
        let mut worst = false;
        for (k, term) in f.terms.iter().enumerate() {
            let x = &f.effects[k];
            if term.factors.contains(&s.within) && !d.random(term) && term.covariates.is_empty() && x.f.is_finite() {
                let at = |e: f64| f_sf(x.f, x.df * e, x.error_df * e);
                worst |= (x.p < 0.05) != (at(s.greenhouse) < 0.05);
                c.push(vec![names[k].as_str().into(), x.f.into(), x.p.into(), at(s.greenhouse).into(), at(s.huynh).into()]);
            }
        }
        if !c.rows.is_empty() {
            out.tables.insert(1, c);
            out.metrics.push(Metric::new("epsilon_gg", t!("ε de Greenhouse-Geisser"), s.greenhouse));
            out.metrics.push(Metric::new("epsilon_hf", t!("ε de Huynh-Feldt"), s.huynh));
            let bad = s.mauchly.is_some_and(|m| m.2 < 0.05) || s.greenhouse < 0.75;
            let mut k = check(
                "sphericity",
                t!("Esfericidad"),
                if bad { Status::Warn } else { Status::Ok },
                if bad { tf!("Las medidas de {} en cada {} no son esféricas (ε = {}): usa los valores p corregidos.", w, d.factors[s.subject].name, num(s.greenhouse, 3)) } else { tf!("Las medidas de {} en cada {} son compatibles con la esfericidad (ε = {}).", w, d.factors[s.subject].name, num(s.greenhouse, 3)) },
            );
            if let Some((stat, _, q)) = s.mauchly {
                (k.statistic, k.p_value) = (Some(stat), Some(q));
            }
            out.assumptions.push(k);
            if worst {
                out.interpretation.push(t!("La corrección de Greenhouse-Geisser cambia la conclusión de algún efecto: guíate por el valor p corregido.").into());
            }
        }
    }
    if f.dropped > 0 {
        out.assumptions.push(check("empty_cells", t!("Celdas vacías"), Status::Warn, tf!("Faltan combinaciones de niveles: {} coeficientes no se pueden estimar y se han quitado.", f.dropped)));
    }
    let strong: Vec<String> = f.effects.iter().enumerate().filter(|e| e.1.p < p.alpha).map(|(k, e)| format!("{} ({})", names[k], p_value(e.p))).collect();
    out.interpretation.insert(0, if strong.is_empty() { t!("Ningún efecto es significativo.").to_string() } else { tf!("Efectos significativos: {}.", strong.join(", ")) });
    if let Some(a) = absorbed {
        out.interpretation.push(tf!("Con una sola observación por celda, la interacción {} no se distingue del error y hace de residuo.", a));
    }
    if !f.components.is_empty() {
        out.interpretation.push(t!("Cada efecto se contrasta con el error que indican sus cuadrados medios esperados, y no siempre con el residuo.").into());
    }
    out.payload = json!({ "fit": fit_summary(&out.title, &out.subtitle, "models.general", &p.response, &d.y, &f.fitted, f.keep.len()), "rows": d.rows.len() });
    Ok(out)
}
