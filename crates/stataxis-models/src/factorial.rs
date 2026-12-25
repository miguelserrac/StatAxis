//! Factorial linear models with sum-to-zero contrasts: type III sums of
//! squares, least-squares means, stepwise simplification and best conditions.

use faer::Mat;
use stataxis_core::{t, tf, Result, StatError, Table};
use stataxis_stats::descriptive::{mean, variance};
use stataxis_stats::dist::{f_critical, f_sf, t_quantile};
use stataxis_stats::dunnett::Dunnett;
use stataxis_stats::linalg::{from_columns, least_squares, solve_spd};
use stataxis_stats::studentized::studentized_range_critical;
use std::collections::BTreeSet;

/// Factors of a term by position, in ascending order.
pub type Term = Vec<usize>;

#[derive(Debug, Clone)]
pub struct FactorColumn {
    pub name: String,
    pub codes: Vec<usize>,
    pub levels: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct Data {
    pub response: String,
    pub factors: Vec<FactorColumn>,
    pub y: Vec<f64>,
    /// Row of the table of every observation.
    pub rows: Vec<usize>,
}

impl Data {
    /// Complete rows of the response and the factors.
    pub fn read(table: &Table, response: &str, factors: &[String]) -> Result<Self> {
        if factors.is_empty() {
            return Err(StatError::invalid(t!("Elige al menos un factor.")));
        }
        if factors.len() > 12 {
            return Err(StatError::invalid(t!("El ANOVA admite hasta 12 factores.")));
        }
        if factors.iter().any(|f| f == response) || factors.iter().collect::<BTreeSet<_>>().len() < factors.len() {
            return Err(StatError::invalid(t!("La respuesta y los factores deben ser columnas distintas.")));
        }
        let y = table.numeric(response)?;
        let read: Vec<stataxis_core::Factor> = factors.iter().map(|f| table.factor(f)).collect::<Result<_>>()?;
        let rows: Vec<usize> = (0..y.len()).filter(|i| y[*i].is_finite() && read.iter().all(|f| f.codes[*i].is_some())).collect();
        let columns = factors
            .iter()
            .zip(&read)
            .map(|(name, f)| {
                let codes: Vec<usize> = rows.iter().filter_map(|i| f.codes[*i]).collect();
                // Levels without data after dropping incomplete rows disappear.
                let used: Vec<usize> = codes.iter().copied().collect::<BTreeSet<_>>().into_iter().collect();
                if used.len() < 2 {
                    return Err(StatError::invalid(tf!("El factor «{}» necesita al menos dos niveles con datos.", name)));
                }
                if used.len() > 50 {
                    return Err(StatError::invalid(tf!("«{}» tiene {} niveles; el máximo es 50. ¿Es una variable cuantitativa?", name, used.len())));
                }
                let position = |c: &usize| used.binary_search(c).unwrap_or(0);
                Ok(FactorColumn { name: name.clone(), codes: codes.iter().map(position).collect(), levels: used.iter().map(|u| f.levels[*u].clone()).collect() })
            })
            .collect::<Result<_>>()?;
        Ok(Self { response: response.into(), factors: columns, y: rows.iter().map(|i| y[*i]).collect(), rows })
    }

    pub fn n(&self) -> usize {
        self.y.len()
    }

    pub fn name(&self, term: &[usize]) -> String {
        term.iter().map(|f| self.factors[*f].name.as_str()).collect::<Vec<_>>().join(":")
    }

    /// Every term up to an order, simple effects first.
    pub fn terms(&self, order: usize) -> Vec<Term> {
        let k = self.factors.len();
        let mut out: Vec<Term> = (1..1usize << k).filter(|m| m.count_ones() as usize <= order).map(|m| (0..k).filter(|f| m >> f & 1 == 1).collect()).collect();
        out.sort_by(|a, b| a.len().cmp(&b.len()).then_with(|| a.cmp(b)));
        out
    }

    /// Term written with the names of its factors, in any order.
    pub fn find(&self, name: &str) -> Result<Term> {
        self.terms(3)
            .into_iter()
            .find(|t| {
                let mut a: Vec<&str> = t.iter().map(|f| self.factors[*f].name.as_str()).collect();
                let mut b: Vec<&str> = name.split(':').map(str::trim).collect();
                a.sort_unstable();
                b.sort_unstable();
                a == b
            })
            .ok_or_else(|| StatError::invalid(tf!("«{}» no es un efecto de este modelo.", name)))
    }

    pub fn with_response(&self, y: Vec<f64>) -> Self {
        Self { y, ..self.clone() }
    }

    /// Same data without a factor, only with the chosen observations.
    pub fn part(&self, keep: &[usize], without: usize) -> Result<Self> {
        let factors = self
            .factors
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != without)
            .map(|(_, f)| {
                let codes: Vec<usize> = keep.iter().map(|i| f.codes[*i]).collect();
                if codes.iter().collect::<BTreeSet<_>>().len() < f.levels.len() {
                    return Err(StatError::invalid(tf!("En una de las mitades faltan datos de algún nivel de «{}».", f.name)));
                }
                Ok(FactorColumn { codes, ..f.clone() })
            })
            .collect::<Result<_>>()?;
        Ok(Self { response: self.response.clone(), factors, y: keep.iter().map(|i| self.y[*i]).collect(), rows: keep.iter().map(|i| self.rows[*i]).collect() })
    }

    /// Values grouped by the levels of a factor.
    pub fn split(&self, factor: usize, values: &[f64]) -> Vec<(String, Vec<f64>)> {
        let f = &self.factors[factor];
        let mut out: Vec<(String, Vec<f64>)> = f.levels.iter().map(|l| (l.clone(), Vec::new())).collect();
        for (c, v) in f.codes.iter().zip(values) {
            out[*c].1.push(*v);
        }
        out
    }
}

pub fn contains(outer: &[usize], inner: &[usize]) -> bool {
    inner.iter().all(|f| outer.contains(f))
}

#[derive(Debug, Clone)]
pub struct Effect {
    pub term: Term,
    pub ss: f64,
    pub df: f64,
    pub ms: f64,
    pub f: f64,
    pub p: f64,
}

#[derive(Debug, Clone)]
pub struct Fit {
    pub terms: Vec<Term>,
    /// First column of every term; the intercept is column zero.
    starts: Vec<usize>,
    pub beta: Vec<f64>,
    pub xtx_inv: Mat<f64>,
    pub effects: Vec<Effect>,
    pub fitted: Vec<f64>,
    pub residuals: Vec<f64>,
    pub leverage: Vec<f64>,
    /// Residuals over their own standard error.
    pub studentized: Vec<f64>,
    pub sse: f64,
    pub sst: f64,
    pub df: f64,
    pub mse: f64,
}

/// Sum-to-zero coding: the last level is minus the sum of the others.
fn code(level: usize, levels: usize) -> impl Iterator<Item = f64> {
    (0..levels - 1).map(move |j| if level == levels - 1 { -1.0 } else { f64::from(u8::from(level == j)) })
}

/// Products of the codings of the factors of a term.
fn coding(levels: &[(usize, usize)]) -> Vec<f64> {
    levels.iter().fold(vec![1.0], |acc, (l, n)| acc.iter().flat_map(|a| code(*l, *n).map(move |c| a * c)).collect())
}

impl Fit {
    pub fn new(d: &Data, terms: &[Term]) -> Result<Self> {
        let n = d.n();
        let width = |t: &Term| t.iter().map(|f| d.factors[*f].levels.len() - 1).product::<usize>();
        let p = 1 + terms.iter().map(width).sum::<usize>();
        if p > 400 {
            return Err(StatError::invalid(t!("El modelo tendría más de 400 coeficientes. Baja el orden de las interacciones o quita factores.")));
        }
        if n <= p {
            return Err(StatError::invalid(tf!("El modelo tiene {} coeficientes y solo hay {} filas: no queda información para el error. Baja el orden de las interacciones.", p, n)));
        }
        let mut columns = vec![vec![1.0; n]];
        let mut starts = Vec::with_capacity(terms.len());
        for t in terms {
            starts.push(columns.len());
            let mut block = vec![vec![0.0; n]; width(t)];
            for i in 0..n {
                let levels: Vec<(usize, usize)> = t.iter().map(|f| (d.factors[*f].codes[i], d.factors[*f].levels.len())).collect();
                for (c, v) in block.iter_mut().zip(coding(&levels)) {
                    c[i] = v;
                }
            }
            columns.append(&mut block);
        }
        let x = from_columns(&columns);
        let (beta, xtx_inv) = least_squares(x.as_ref(), &d.y, "ANOVA").map_err(|e| match e {
            StatError::SingularMatrix(_) => StatError::invalid(t!("Hay combinaciones de niveles sin datos y algún efecto no se puede estimar. Baja el orden de las interacciones o excluye los efectos afectados.")),
            e => e,
        })?;
        let fitted: Vec<f64> = (0..n).map(|i| (0..p).map(|j| columns[j][i] * beta[j]).sum()).collect();
        let residuals: Vec<f64> = d.y.iter().zip(&fitted).map(|(y, f)| y - f).collect();
        let m = mean(&d.y);
        let sst: f64 = d.y.iter().map(|y| (y - m).powi(2)).sum();
        let sse: f64 = residuals.iter().map(|e| e * e).sum();
        if sst <= 0.0 {
            return Err(StatError::invalid(t!("La variable respuesta es constante.")));
        }
        let df = (n - p) as f64;
        let mse = sse / df;
        let leverage: Vec<f64> = (0..n).map(|i| quadratic(&xtx_inv, &columns.iter().map(|c| c[i]).collect::<Vec<_>>()).min(1.0)).collect();
        let studentized = residuals.iter().zip(&leverage).map(|(e, h)| e / (mse * (1.0 - h).max(1e-12)).sqrt()).collect();
        let effects = terms
            .iter()
            .zip(&starts)
            .map(|(t, s)| {
                let k = width(t);
                let v = Mat::from_fn(k, k, |i, j| xtx_inv[(s + i, s + j)]);
                let b = Mat::from_fn(k, 1, |i, _| beta[s + i]);
                let w = solve_spd(v.as_ref(), b.as_ref(), "ANOVA")?;
                let ss: f64 = (0..k).map(|i| b[(i, 0)] * w[(i, 0)]).sum();
                let ms = ss / k as f64;
                let f = ms / mse;
                Ok(Effect { term: t.clone(), ss, df: k as f64, ms, f, p: f_sf(f, k as f64, df) })
            })
            .collect::<Result<_>>()?;
        Ok(Self { terms: terms.to_vec(), starts, beta, xtx_inv, effects, fitted, residuals, leverage, studentized, sse, sst, df, mse })
    }

    pub fn r_squared(&self) -> f64 {
        1.0 - self.sse / self.sst
    }

    pub fn adjusted(&self) -> f64 {
        1.0 - self.mse / (self.sst / (self.fitted.len() as f64 - 1.0))
    }

    pub fn aic(&self) -> f64 {
        aic(self.sse, self.fitted.len(), self.beta.len())
    }

    pub fn p_of(&self, term: &[usize]) -> Option<f64> {
        self.effects.iter().find(|e| e.term == term).map(|e| e.p)
    }

    pub fn cook(&self) -> Vec<f64> {
        let p = self.beta.len() as f64;
        self.studentized.iter().zip(&self.leverage).map(|(r, h)| r * r * h / ((1.0 - h).max(1e-12) * p)).collect()
    }

    /// Residuals over the error estimated without the observation itself.
    pub fn deleted(&self) -> Vec<f64> {
        self.studentized.iter().map(|r| r * ((self.df - 1.0) / (self.df - r * r).max(1e-12)).sqrt()).collect()
    }

    /// Coefficients of a mean with some factors fixed and the others averaged
    /// with the same weight for every level.
    pub fn contrast(&self, d: &Data, cell: &[(usize, usize)]) -> Vec<f64> {
        let mut l = vec![0.0; self.beta.len()];
        l[0] = 1.0;
        for (t, s) in self.terms.iter().zip(&self.starts) {
            let levels: Option<Vec<(usize, usize)>> = t.iter().map(|f| cell.iter().find(|c| c.0 == *f).map(|c| (c.1, d.factors[*f].levels.len()))).collect();
            if let Some(levels) = levels {
                for (i, v) in coding(&levels).into_iter().enumerate() {
                    l[s + i] = v;
                }
            }
        }
        l
    }

    pub fn estimate(&self, l: &[f64]) -> f64 {
        l.iter().zip(&self.beta).map(|(a, b)| a * b).sum()
    }

    pub fn std_error(&self, l: &[f64]) -> f64 {
        (self.mse * quadratic(&self.xtx_inv, l)).sqrt()
    }

    /// Terms that are not part of a larger one.
    pub fn maximal(&self) -> Vec<&Term> {
        self.terms.iter().filter(|t| !self.terms.iter().any(|o| o.len() > t.len() && contains(o, t))).collect()
    }
}

pub fn aic(sse: f64, n: usize, p: usize) -> f64 {
    let n = n as f64;
    n * ((sse / n).ln() + 1.0 + (2.0 * std::f64::consts::PI).ln()) + 2.0 * p as f64
}

fn quadratic(v: &Mat<f64>, l: &[f64]) -> f64 {
    let used: Vec<usize> = (0..l.len()).filter(|i| l[*i] != 0.0).collect();
    used.iter().map(|i| l[*i] * used.iter().map(|j| v[(*i, *j)] * l[*j]).sum::<f64>()).sum()
}

// -------------------------------------------------------------------- means

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Comparison {
    /// Mínima diferencia significativa de Fisher.
    #[default]
    Lsd,
    /// Diferencia honestamente significativa de Tukey.
    Tukey,
    Bonferroni,
    Scheffe,
    /// Cada nivel frente al de control.
    Dunnett,
}

impl Comparison {
    pub fn label(self) -> &'static str {
        match self {
            Self::Lsd => "LSD",
            Self::Tukey => "Tukey HSD",
            Self::Bonferroni => "Bonferroni",
            Self::Scheffe => t!("Scheffé"),
            Self::Dunnett => "Dunnett",
        }
    }

    /// Method for the intervals of the means: Dunnett's only works with differences.
    pub fn of_means(self) -> Self {
        if self == Self::Dunnett { Self::Lsd } else { self }
    }

    /// Multiple of the standard error of a difference that makes it significant
    /// among `k` means.
    pub fn critical(self, k: usize, df: f64, alpha: f64) -> f64 {
        let pairs = (k * (k - 1) / 2) as f64;
        match self {
            Self::Lsd | Self::Dunnett => t_quantile(1.0 - alpha / 2.0, df),
            Self::Tukey => studentized_range_critical(alpha, k, df) / 2f64.sqrt(),
            Self::Bonferroni => t_quantile(1.0 - alpha / (2.0 * pairs), df),
            Self::Scheffe => ((k as f64 - 1.0) * f_critical(alpha, k as f64 - 1.0, df)).sqrt(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct CellMean {
    /// Level of each factor of the term.
    pub levels: Vec<usize>,
    pub n: usize,
    pub mean: f64,
    pub se: f64,
    pub low: f64,
    pub high: f64,
    contrast: Vec<f64>,
}

impl CellMean {
    pub fn overlaps(&self, other: &Self) -> bool {
        self.low <= other.high && other.low <= self.high
    }
}

/// Least-squares means of a term. Their half width is the critical value times
/// the standard error over √2, so that two intervals that do not overlap mean a
/// significant difference.
pub fn means(d: &Data, fit: &Fit, term: &[usize], method: Comparison, confidence: f64) -> Vec<CellMean> {
    let cells = grid(d, term);
    let half = method.critical(cells.len(), fit.df, 1.0 - confidence) / 2f64.sqrt();
    cells
        .into_iter()
        .map(|levels| {
            let cell: Vec<(usize, usize)> = term.iter().copied().zip(levels.iter().copied()).collect();
            let contrast = fit.contrast(d, &cell);
            let (mean, se) = (fit.estimate(&contrast), fit.std_error(&contrast));
            let n = (0..d.n()).filter(|i| cell.iter().all(|(f, l)| d.factors[*f].codes[*i] == *l)).count();
            CellMean { levels, n, mean, se, low: mean - half * se, high: mean + half * se, contrast }
        })
        .collect()
}

/// Every combination of the levels of some factors, the last one changing first.
pub fn grid(d: &Data, factors: &[usize]) -> Vec<Vec<usize>> {
    factors.iter().fold(vec![vec![]], |acc, f| {
        acc.iter().flat_map(|c: &Vec<usize>| (0..d.factors[*f].levels.len()).map(move |l| c.iter().copied().chain([l]).collect())).collect()
    })
}

#[derive(Debug, Clone)]
pub struct Difference {
    pub a: usize,
    pub b: usize,
    pub difference: f64,
    pub margin: f64,
}

/// Every pair of means with the difference from which it is significant.
pub fn differences(fit: &Fit, cells: &[CellMean], method: Comparison, confidence: f64) -> Vec<Difference> {
    let q = method.critical(cells.len(), fit.df, 1.0 - confidence);
    let mut out = Vec::new();
    for a in 0..cells.len() {
        for b in a + 1..cells.len() {
            let l: Vec<f64> = cells[a].contrast.iter().zip(&cells[b].contrast).map(|(x, y)| x - y).collect();
            out.push(Difference { a, b, difference: fit.estimate(&l), margin: q * fit.std_error(&l) });
        }
    }
    out
}

/// Every mean against that of the control, with Dunnett's margin and p-value.
pub fn against(fit: &Fit, cells: &[CellMean], control: usize, confidence: f64) -> Vec<(Difference, f64)> {
    let others: Vec<usize> = (0..cells.len()).filter(|i| *i != control).collect();
    let l: Vec<Vec<f64>> = others.iter().map(|i| cells[*i].contrast.iter().zip(&cells[control].contrast).map(|(x, y)| x - y).collect()).collect();
    let var: Vec<f64> = l.iter().map(|l| fit.std_error(l).powi(2)).collect();
    if var.iter().any(|v| v.is_nan() || *v <= 0.0) {
        return vec![];
    }
    let covariance: Vec<Vec<f64>> = (0..l.len())
        .map(|i| (0..l.len()).map(|j| if i == j { var[i] } else { (fit.std_error(&l[i].iter().zip(&l[j]).map(|(a, b)| a + b).collect::<Vec<_>>()).powi(2) - var[i] - var[j]) / 2.0 }).collect())
        .collect();
    let d = Dunnett::new(&covariance, fit.df);
    let q = d.critical(1.0 - confidence);
    others
        .iter()
        .enumerate()
        .map(|(i, a)| {
            let (difference, se) = (fit.estimate(&l[i]), var[i].sqrt());
            (Difference { a: *a, b: control, difference, margin: q * se }, d.sf((difference / se).abs()))
        })
        .collect()
}

// ----------------------------------------------------------- simplification

#[derive(Debug, Clone)]
pub struct Step {
    pub reason: &'static str,
    pub removed: Vec<Term>,
    pub kept: usize,
    pub mse: f64,
    pub r_squared: f64,
    pub df: f64,
}

pub const KEEP: f64 = 0.10;
pub const SIGNIFICANT: f64 = 0.05;

/// Reduces the model step by step, fitting it again after each one.
///
/// Interactions go first, from the highest order. When all of an order have
/// p > 0.10 only the smallest stays; when none is below 0.05 those between 0.05
/// and 0.10 stay; otherwise only those below 0.05. An interaction left alone that
/// is still above 0.10 after the new fit goes too. Then the simple effects with
/// p > 0.10 leave, the least significant first. What a remaining interaction
/// needs always stays.
pub fn simplify(d: &Data, start: Vec<Term>) -> Result<(Fit, Vec<Step>)> {
    let mut fit = Fit::new(d, &start)?;
    let mut steps = Vec::new();
    loop {
        let highest = fit.terms.iter().map(Vec::len).max().unwrap_or(0);
        let mut change = None;
        for order in (1..=highest).rev() {
            // Terms inside a larger one that stays are not judged.
            let free: Vec<&Effect> = fit.effects.iter().filter(|e| e.term.len() == order && !fit.terms.iter().any(|o| o.len() > order && contains(o, &e.term))).collect();
            let least = free.iter().max_by(|a, b| a.p.total_cmp(&b.p));
            let Some(least) = least else { continue };
            let (remove, reason): (Vec<Term>, _) = if order == 1 {
                if least.p <= KEEP {
                    continue;
                }
                (vec![least.term.clone()], t!("Efecto simple con p > 0,10 y sin interacciones en el modelo"))
            } else {
                let best = free.iter().map(|e| e.p).fold(f64::INFINITY, f64::min);
                let above = |limit: f64| free.iter().filter(|e| e.p >= limit).map(|e| e.term.clone()).collect::<Vec<_>>();
                if best > KEEP && free.len() == 1 {
                    (vec![free[0].term.clone()], t!("La única interacción que queda tiene p > 0,10"))
                } else if best > KEEP {
                    (free.iter().filter(|e| e.p > best).map(|e| e.term.clone()).collect(), t!("Todas las interacciones tienen p > 0,10: queda la de menor p"))
                } else if best >= SIGNIFICANT {
                    (free.iter().filter(|e| e.p > KEEP).map(|e| e.term.clone()).collect(), t!("Ninguna interacción baja de 0,05: quedan las de 0,05 a 0,10"))
                } else {
                    (above(SIGNIFICANT), t!("Hay interacciones con p < 0,05: solo quedan esas"))
                }
            };
            if !remove.is_empty() {
                change = Some((remove, reason));
                break;
            }
        }
        let Some((removed, reason)) = change else { return Ok((fit, steps)) };
        let left: Vec<Term> = fit.terms.iter().filter(|t| !removed.contains(t)).cloned().collect();
        if left.is_empty() {
            // Without any effect there would be no model to show.
            return Ok((fit, steps));
        }
        fit = Fit::new(d, &left)?;
        steps.push(Step { reason, removed, kept: left.len(), mse: fit.mse, r_squared: fit.r_squared(), df: fit.df });
    }
}

// ----------------------------------------------------------- best conditions

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Goal {
    #[default]
    Max,
    Min,
    /// Sin buscar condiciones óptimas.
    None,
}

#[derive(Debug, Clone)]
pub struct Choice {
    pub factor: usize,
    pub levels: Vec<usize>,
    /// Levels as good as the best, left out for their larger variance.
    pub discarded: Vec<usize>,
    pub in_model: bool,
}

#[derive(Debug, Clone)]
pub struct Optimum {
    pub choices: Vec<Choice>,
    /// Observations that meet the conditions.
    pub runs: Vec<usize>,
    pub predicted: f64,
    /// Leverage of the average condition.
    pub leverage: f64,
    /// Standard deviation of the residuals of those observations.
    pub group_std: f64,
}

pub fn optimum(d: &Data, fit: &Fit, goal: Goal, method: Comparison, confidence: f64) -> Result<Option<Optimum>> {
    let sign = match goal {
        Goal::Max => 1.0,
        Goal::Min => -1.0,
        Goal::None => return Ok(None),
    };
    let used: Vec<usize> = (0..d.factors.len()).filter(|f| fit.terms.iter().any(|t| t.contains(f))).collect();
    let size: usize = used.iter().map(|f| d.factors[*f].levels.len()).product();
    if size > 50_000 {
        return Err(StatError::invalid(t!("Hay demasiadas combinaciones de niveles para buscar las condiciones óptimas.")));
    }
    let value = |levels: &[usize]| {
        let cell: Vec<(usize, usize)> = used.iter().copied().zip(levels.iter().copied()).collect();
        sign * fit.estimate(&fit.contrast(d, &cell))
    };
    let best = grid(d, &used).into_iter().map(|c| (value(&c), c)).fold((f64::NEG_INFINITY, vec![]), |a, b| if b.0 > a.0 + 1e-12 * a.0.abs().min(1e300) { b } else { a }).1;
    let maximal = fit.maximal();
    let tables: Vec<(&Term, Vec<CellMean>)> = maximal.into_iter().map(|t| (t, means(d, fit, t, method, confidence))).collect();
    let at = |f: usize| used.iter().position(|u| *u == f).map(|i| best[i]);
    let choices: Vec<Choice> = (0..d.factors.len())
        .map(|f| {
            let count = d.factors[f].levels.len();
            let own = at(f);
            // A level is as good as the best one when their intervals overlap in
            // every effect in which the factor takes part.
            let mut levels: Vec<usize> = (0..count)
                .filter(|l| {
                    own.is_none()
                        || tables.iter().filter(|(t, _)| t.contains(&f)).all(|(t, cells)| {
                            let find = |level: Option<usize>| {
                                let want: Vec<usize> = t.iter().map(|g| if *g == f { level.unwrap_or(0) } else { at(*g).unwrap_or(0) }).collect();
                                cells.iter().find(|c| c.levels == want)
                            };
                            find(own).zip(find(Some(*l))).is_some_and(|(a, b)| a.overlaps(b))
                        })
                })
                .collect();
            let spread: Vec<(f64, f64)> = d.split(f, &fit.residuals).iter().map(|g| (variance(&g.1), g.1.len() as f64 - 1.0)).collect();
            let steady = levels.iter().copied().filter(|l| spread[*l].0.is_finite()).min_by(|a, b| spread[*a].0.total_cmp(&spread[*b].0));
            let mut discarded = Vec::new();
            if let Some(s) = steady {
                discarded = levels.iter().copied().filter(|l| *l != s && f_sf(spread[*l].0 / spread[s].0, spread[*l].1, spread[s].1) < SIGNIFICANT).collect();
                levels.retain(|l| !discarded.contains(l));
            }
            Choice { factor: f, levels, discarded, in_model: own.is_some() }
        })
        .collect();
    let runs: Vec<usize> = (0..d.n()).filter(|i| choices.iter().all(|c| c.levels.contains(&d.factors[c.factor].codes[*i]))).collect();
    // The condition is the average of its runs, or of its cells when nobody tried it.
    let points: Vec<Vec<(usize, usize)>> = if runs.is_empty() {
        used.iter().fold(vec![vec![]], |acc: Vec<Vec<(usize, usize)>>, f| {
            acc.iter().flat_map(|c| choices[*f].levels.iter().map(move |l| c.iter().copied().chain([(*f, *l)]).collect())).collect()
        })
    } else {
        runs.iter().map(|i| used.iter().map(|f| (*f, d.factors[*f].codes[*i])).collect()).collect()
    };
    let mut l = vec![0.0; fit.beta.len()];
    for p in &points {
        for (a, b) in l.iter_mut().zip(fit.contrast(d, p)) {
            *a += b / points.len() as f64;
        }
    }
    let residuals: Vec<f64> = runs.iter().map(|i| fit.residuals[*i]).collect();
    Ok(Some(Optimum { predicted: fit.estimate(&l), leverage: quadratic(&fit.xtx_inv, &l), group_std: variance(&residuals).sqrt(), choices, runs }))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use stataxis_core::Column;

    /// Unbalanced 2×3×2 design, the same one given to statsmodels.
    const DATA: &str = "a1,b1,c1,4.64;a1,b1,c1,4.4;a1,b1,c1,4.89;a1,b1,c2,5.61;a1,b1,c2,5.15;a1,b2,c1,5.25;a1,b2,c1,5.15;a1,b2,c1,5.84;a1,b2,c2,6.34;a1,b2,c2,5.72;a1,b2,c2,5.05;a1,b3,c1,5.67;a1,b3,c1,6.82;a1,b3,c1,6.19;a1,b3,c2,5.42;a1,b3,c2,6.16;a2,b1,c1,5.58;a2,b1,c1,5.48;a2,b1,c2,6.15;a2,b1,c2,5.87;a2,b1,c2,5.63;a2,b2,c1,6.48;a2,b2,c1,6.67;a2,b2,c1,5.56;a2,b2,c2,6.28;a2,b2,c2,5.96;a2,b2,c2,6.32;a2,b3,c1,8.11;a2,b3,c1,8.08;a2,b3,c2,8.06;a2,b3,c2,7.73;a2,b3,c2,8.02";

    pub(crate) fn table() -> Table {
        let cells: Vec<Vec<&str>> = DATA.split(';').map(|r| r.split(',').collect()).collect();
        let text = |j: usize| cells.iter().map(|r| Some(r[j])).collect::<Vec<_>>();
        Table::new(vec![
            Column::text("a", &text(0)),
            Column::text("b", &text(1)),
            Column::text("c", &text(2)),
            Column::numeric("y", cells.iter().map(|r| r[3].parse().unwrap()).collect()),
        ])
    }

    fn data() -> Data {
        Data::read(&table(), "y", &["a".into(), "b".into(), "c".into()]).unwrap()
    }

    fn near(a: f64, b: f64, e: f64) {
        assert!((a - b).abs() <= e * (1.0 + b.abs()), "{a} vs {b}");
    }

    /// statsmodels: `anova_lm(typ=3)` with `C(·, Sum)`.
    #[test]
    fn type_three_matches_statsmodels() {
        let d = data();
        let two = Fit::new(&d, &d.terms(2)).unwrap();
        let expected = [
            ("a", 9.6528148810, 61.8865177393, 0.0000000779),
            ("b", 14.9092613187, 47.7934300231, 0.0000000098),
            ("c", 0.1157625, 0.7421812288, 0.3982559348),
            ("a:b", 2.9664262821, 9.5092361653, 0.0010565138),
            ("a:c", 0.0518584615, 0.3324770691, 0.5700573839),
            ("b:c", 0.8517934615, 2.7305263707, 0.0872490053),
        ];
        for (e, (name, ss, f, p)) in two.effects.iter().zip(expected) {
            assert_eq!(d.name(&e.term), name);
            near(e.ss, ss, 1e-9);
            near(e.f, f, 1e-9);
            near(e.p, p, 2e-10);
        }
        near(two.mse, 0.15597605477855486, 1e-12);
        near(two.r_squared(), 0.8917999314145829, 1e-12);
        let three = Fit::new(&d, &d.terms(3)).unwrap();
        near(three.effects[6].ss, 0.1694898718, 1e-9);
        near(three.effects[6].p, 0.6025752050, 1e-9);
        near(three.effects[1].ss, 13.7816283333, 1e-9);
    }

    #[test]
    fn means_and_influence_match_statsmodels() {
        let d = data();
        let terms: Vec<Term> = ["a", "b", "c", "b:a"].iter().map(|t| d.find(t).unwrap()).collect();
        let fit = Fit::new(&d, &terms).unwrap();
        near(fit.aic(), 40.84453241802912, 1e-10);
        for (cell, m, se, half) in [
            (vec![(0, 0)], 5.5242649573, 0.1049614176, 0.1528567480),
            (vec![(1, 2)], 7.0260, 0.1316833342, 0.1917722406),
            (vec![(0, 1), (1, 2)], 7.9877692308, 0.1868242895, 0.2720747679),
            (vec![(2, 0)], 6.0225128205, 0.1049614176, 0.1528567480),
        ] {
            let term: Term = cell.iter().map(|c| c.0).collect();
            let levels: Vec<usize> = cell.iter().map(|c| c.1).collect();
            let all = means(&d, &fit, &term, Comparison::Lsd, 0.95);
            let own = all.iter().find(|c| c.levels == levels).unwrap();
            near(own.mean, m, 1e-9);
            near(own.se, se, 1e-9);
            near((own.high - own.low) / 2.0, half, 1e-9);
        }
        for (method, q) in [(Comparison::Tukey, 2.4908301218470865), (Comparison::Scheffe, 2.601995373342992), (Comparison::Bonferroni, 2.565978552077901)] {
            near(method.critical(3, 25.0, 0.05), q, 2e-6);
        }
        let b = means(&d, &fit, &[1], Comparison::Lsd, 0.95);
        let pair = &differences(&fit, &b, Comparison::Bonferroni, 0.95)[1];
        near(pair.margin, 0.18622835720061828 * 2.565978552077901, 1e-9);
        near(fit.studentized[0], -0.6774826684763965, 1e-10);
        near(fit.deleted()[0], -0.6699733535456641, 1e-10);
        near(fit.leverage[0], 0.22051282051282062, 1e-10);
        near(fit.cook()[0], 0.018549115546704572, 1e-10);
    }

    #[test]
    fn simplification_follows_the_rules() {
        let d = data();
        let (fit, steps) = simplify(&d, d.terms(2)).unwrap();
        // Only a:b is below 0.05, so the other interactions leave together; then c, alone and with p = 0.42.
        let names: Vec<String> = fit.terms.iter().map(|t| d.name(t)).collect();
        assert_eq!(names, ["a", "b", "a:b"]);
        assert_eq!(steps.iter().map(|s| s.removed.len()).collect::<Vec<_>>(), [2, 1]);
        let (simple, _) = simplify(&d, d.terms(1)).unwrap();
        assert_eq!(simple.terms, [vec![0], vec![1]]);
        // Third order: a:b:c is alone and above 0.10.
        let (three, steps) = simplify(&d, d.terms(3)).unwrap();
        assert_eq!(three.terms, fit.terms);
        assert_eq!(steps[0].removed, [vec![0, 1, 2]]);
    }

    #[test]
    fn best_conditions_are_found_and_counted() {
        let d = data();
        let (fit, _) = simplify(&d, d.terms(2)).unwrap();
        let o = optimum(&d, &fit, Goal::Max, Comparison::Lsd, 0.95).unwrap().unwrap();
        // a2 with b3 is clearly the best; c does not matter.
        assert_eq!((o.choices[0].levels.as_slice(), o.choices[1].levels.as_slice()), (&[1][..], &[2][..]));
        assert_eq!(o.choices[2].levels, [0, 1]);
        assert_eq!(o.runs.len(), 5);
        near(o.predicted, 8.0, 1e-10);
        near(o.leverage, 0.2, 1e-10);
        let low = optimum(&d, &fit, Goal::Min, Comparison::Lsd, 0.95).unwrap().unwrap();
        assert_eq!((low.choices[0].levels.as_slice(), low.choices[1].levels.as_slice()), (&[0][..], &[0][..]));
    }

    #[test]
    fn impossible_models_are_explained() {
        let t = Table::new(vec![Column::text("a", &[Some("x"), Some("x"), Some("y"), Some("y"), Some("x")]), Column::text("b", &[Some("1"), Some("1"), Some("2"), Some("2"), Some("1")]), Column::numeric("y", vec![1.0, 2.0, 3.0, 4.0, 5.0])]);
        let d = Data::read(&t, "y", &["a".into(), "b".into()]).unwrap();
        assert!(Fit::new(&d, &d.terms(1)).is_err());
        assert!(Data::read(&t, "y", &["y".into()]).is_err());
        assert!(d.find("a:z").is_err());
    }
}
