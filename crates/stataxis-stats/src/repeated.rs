//! Tests of measures repeated on the same subjects: Friedman, McNemar and
//! Cochran's Q.

use crate::analysis::{check_alpha, default_alpha, p_metric, size_word, verdict};
use crate::assumptions::check;
use crate::descriptive::{box_group, mean, median, ranks};
use crate::dist::{bonferroni, chi2_sf, f_sf, holm, norm_quantile, norm_two_sided};
use crate::nonparametric::sign_counts;
use crate::samples::{exact_limits, Alternative};
use crate::studentized::studentized_range_sf;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;
use stataxis_core::format::{num, p_value, pct};
use stataxis_core::{t, tf, AnalysisResult, BarSeries, Cell, Chart, ChartData, Marker, Metric, Module, NumberFormat as Nf, QuickAction, Result, ResultTable, StatError, Status, Table};

const KIND: &str = "stats.repeated";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RepeatedTest {
    /// Tres o más medidas numéricas u ordinales de cada sujeto.
    #[default]
    Friedman,
    /// Dos medidas de sí o no de cada sujeto.
    Mcnemar,
    /// Tres o más medidas de sí o no de cada sujeto.
    Cochran,
}

impl RepeatedTest {
    fn label(self) -> &'static str {
        match self {
            Self::Friedman => "Friedman",
            Self::Mcnemar => "McNemar",
            Self::Cochran => t!("Q de Cochran"),
        }
    }
}

/// How the p-value of a pair of proportions is found.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Exactness {
    /// Exacta con menos de 25 cambios y asintótica con corrección en otro caso.
    #[default]
    Auto,
    Exact,
    /// χ² con la corrección de continuidad de Edwards.
    Asymptotic,
    /// χ² sin corrección.
    Uncorrected,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PairCorrection {
    #[default]
    Holm,
    Bonferroni,
    /// Rango estudentizado, solo tras Friedman.
    Nemenyi,
}

impl PairCorrection {
    fn label(self) -> &'static str {
        match self {
            Self::Holm => "Holm",
            Self::Bonferroni => "Bonferroni",
            Self::Nemenyi => "Nemenyi",
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct RepeatedParams {
    pub test: RepeatedTest,
    /// Una columna por medida y una fila por sujeto. Vacío si cada fila es una medida.
    #[serde(default)]
    pub columns: Vec<String>,
    /// Con una fila por medida, la columna del resultado.
    #[serde(default)]
    pub value: Option<String>,
    /// Con una fila por medida, la columna que dice qué medida o condición es.
    #[serde(default)]
    pub condition: Option<String>,
    /// Con una fila por medida, la columna que identifica al sujeto o bloque.
    #[serde(default)]
    pub subject: Option<String>,
    /// Usa las columnas de una fila por medida.
    #[serde(default)]
    pub long: bool,
    /// En McNemar y Cochran, valor que cuenta como éxito; los demás son fracasos.
    #[serde(default)]
    pub positive: Option<String>,
    #[serde(default)]
    pub method: Exactness,
    /// Corrección de las comparaciones por parejas.
    #[serde(default)]
    pub correction: PairCorrection,
    #[serde(default = "default_alpha")]
    pub alpha: f64,
}

// ------------------------------------------------------------------- engines

#[derive(Debug, Clone, PartialEq)]
pub struct Friedman {
    /// Mean rank of each condition.
    pub ranks: Vec<f64>,
    pub statistic: f64,
    pub df: f64,
    pub p_value: f64,
    /// Kendall's coefficient of concordance.
    pub w: f64,
    /// Iman and Davenport's F with its p-value.
    pub f: f64,
    pub f_p: f64,
}

/// Rows are the blocks and columns the conditions.
pub fn friedman(rows: &[Vec<f64>]) -> Result<Friedman> {
    let (n, k) = (rows.len() as f64, rows.first().map_or(0, Vec::len));
    if k < 3 {
        return Err(StatError::invalid(t!("Friedman compara tres o más medidas. Con dos, usa Wilcoxon.")));
    }
    if rows.len() < 3 {
        return Err(StatError::insufficient("Friedman", 3, rows.len()));
    }
    let (mut sum, mut ties) = (vec![0.0; k], 0.0);
    for r in rows {
        let (q, t) = ranks(r);
        sum.iter_mut().zip(q).for_each(|(s, q)| *s += q);
        ties += t;
    }
    let c = k as f64;
    let spread = 1.0 - ties / (n * c * (c * c - 1.0));
    if spread <= 1e-12 {
        return Err(StatError::invalid(t!("Cada sujeto tiene el mismo valor en todas las medidas: no hay nada que comparar.")));
    }
    let statistic = (12.0 / (n * c * (c + 1.0)) * sum.iter().map(|s| s * s).sum::<f64>() - 3.0 * n * (c + 1.0)) / spread;
    let statistic = statistic.max(0.0);
    let (df, w) = (c - 1.0, statistic / (n * (c - 1.0)));
    let f = if w >= 1.0 { f64::INFINITY } else { (n - 1.0) * w / (1.0 - w) };
    Ok(Friedman { ranks: sum.iter().map(|s| s / n).collect(), statistic, df, p_value: chi2_sf(statistic, df), w, f, f_p: if f.is_finite() { f_sf(f, df, df * (n - 1.0)) } else { 0.0 } })
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mcnemar {
    /// Subjects that go from success to failure and from failure to success.
    pub lost: f64,
    pub gained: f64,
    pub exact: f64,
    /// With Edwards' correction and without any.
    pub corrected: (f64, f64),
    pub plain: (f64, f64),
}

pub fn mcnemar(lost: usize, gained: usize) -> Mcnemar {
    let (b, c) = (lost as f64, gained as f64);
    let chi = |d: f64| if b + c > 0.0 { (d * d / (b + c), chi2_sf(d * d / (b + c), 1.0)) } else { (0.0, 1.0) };
    let exact = sign_counts(lost, gained).map_or(1.0, |(low, high)| (2.0 * low.min(high)).min(1.0));
    Mcnemar { lost: b, gained: c, exact, corrected: chi(((b - c).abs() - 1.0).max(0.0)), plain: chi(b - c) }
}

impl Mcnemar {
    fn p(&self, m: Exactness) -> f64 {
        match self.used(m) {
            Exactness::Asymptotic => self.corrected.1,
            Exactness::Uncorrected => self.plain.1,
            _ => self.exact,
        }
    }
    fn used(&self, m: Exactness) -> Exactness {
        match m {
            Exactness::Auto => if self.lost + self.gained < 25.0 { Exactness::Exact } else { Exactness::Asymptotic },
            m => m,
        }
    }
}

/// Bonett and Price's limits of the difference between two paired proportions.
pub fn paired_limits(lost: f64, gained: f64, n: f64, alpha: f64) -> (f64, f64) {
    let (a, b) = ((lost + 1.0) / (n + 2.0), (gained + 1.0) / (n + 2.0));
    let half = norm_quantile(1.0 - alpha / 2.0) * ((a + b - (a - b).powi(2)) / (n + 2.0)).sqrt();
    ((b - a - half).max(-1.0), (b - a + half).min(1.0))
}

/// Cochran's Q and the number of rows that inform it.
pub fn cochran_q(rows: &[Vec<bool>]) -> Result<(f64, f64, usize)> {
    let k = rows.first().map_or(0, Vec::len);
    if k < 3 {
        return Err(StatError::invalid(t!("La Q de Cochran compara tres o más medidas. Con dos, usa McNemar.")));
    }
    let row: Vec<f64> = rows.iter().map(|r| r.iter().filter(|v| **v).count() as f64).collect();
    let column: Vec<f64> = (0..k).map(|j| rows.iter().filter(|r| r[j]).count() as f64).collect();
    let (c, total) = (k as f64, row.iter().sum::<f64>());
    let below = c * total - row.iter().map(|r| r * r).sum::<f64>();
    if below <= 0.0 {
        return Err(StatError::invalid(t!("Cada sujeto tiene el mismo valor en todas las medidas: no hay nada que comparar.")));
    }
    let q = (c - 1.0) * (c * column.iter().map(|v| v * v).sum::<f64>() - total * total) / below;
    Ok((q, chi2_sf(q, c - 1.0), row.iter().filter(|r| **r > 0.0 && **r < c).count()))
}

// ------------------------------------------------------------------ analyses

/// Rows of the table that hold the measures of one subject.
type Blocks = Vec<Vec<usize>>;

/// Names of the measures and, for each subject with all of them, where they are.
fn layout(table: &Table, p: &RepeatedParams, known: &dyn Fn(&str, usize) -> Result<bool>) -> Result<(Vec<String>, Blocks, usize)> {
    if !p.long {
        if p.columns.len() < 2 {
            return Err(StatError::invalid(t!("Elige al menos dos columnas: una por medida.")));
        }
        let mut rows = vec![];
        for i in 0..table.n_rows() {
            let mut all = true;
            for c in &p.columns {
                all &= known(c, i)?;
            }
            if all {
                rows.push(vec![i; p.columns.len()]);
            }
        }
        let out = table.n_rows() - rows.len();
        return Ok((p.columns.clone(), rows, out));
    }
    let need = |c: &Option<String>, what: &str| c.clone().filter(|c| !c.is_empty()).ok_or_else(|| StatError::invalid(tf!("Indica la columna de {}.", what)));
    let (value, condition, subject) = (need(&p.value, t!("los resultados"))?, need(&p.condition, t!("las condiciones"))?, need(&p.subject, t!("los sujetos"))?);
    if value == condition || value == subject || condition == subject {
        return Err(StatError::invalid(t!("Los resultados, las condiciones y los sujetos deben estar en tres columnas distintas.")));
    }
    let (c, s) = (table.factor(&condition)?, table.factor(&subject)?);
    if c.levels.len() > 50 {
        return Err(StatError::invalid(tf!("«{}» tiene {} grupos; el máximo es 50. Elige una variable categórica.", condition, c.levels.len())));
    }
    let mut at = vec![vec![None; c.levels.len()]; s.levels.len()];
    for i in 0..table.n_rows() {
        let (Some(a), Some(b)) = (s.codes[i], c.codes[i]) else { continue };
        if !known(&value, i)? {
            continue;
        }
        if at[a][b].replace(i).is_some() {
            return Err(StatError::invalid(tf!("«{}» tiene más de un valor en «{}». Cada sujeto debe aparecer una vez en cada condición.", s.levels[a], c.levels[b])));
        }
    }
    let total = at.len();
    let rows: Blocks = at.into_iter().filter_map(|r| r.into_iter().collect()).collect();
    let out = total - rows.len();
    Ok((c.levels, rows, out))
}

pub fn repeated(table: &Table, p: &RepeatedParams) -> Result<AnalysisResult> {
    check_alpha(p.alpha)?;
    let mut out = AnalysisResult::new(Module::Stats, p.test.label());
    let missing = if p.test == RepeatedTest::Friedman { numbers(table, p, &mut out)? } else { proportions(table, p, &mut out)? };
    if missing > 0 {
        out.interpretation.push(tf!("Sujetos sin alguna medida que no entran en el análisis: {}.", missing));
    }
    Ok(out)
}

fn pair_text(name: &str, pairs: &[String], total: usize) -> String {
    if pairs.is_empty() {
        tf!("{} no encuentra ninguna pareja de medidas significativamente distinta.", name)
    } else {
        let shown = pairs.iter().take(8).cloned().collect::<Vec<_>>().join("; ");
        tf!("{}: difieren {} de {} parejas ({}{}).", name, pairs.len(), total, shown, if pairs.len() > 8 { t!("; y otros") } else { "" })
    }
}

fn numbers(table: &Table, p: &RepeatedParams, out: &mut AnalysisResult) -> Result<usize> {
    let known = |c: &str, i: usize| table.numeric(c).map(|v| v[i].is_finite());
    let (names, blocks, missing) = layout(table, p, &known)?;
    let columns: Vec<&[f64]> = if p.long { let v = table.numeric(p.value.as_deref().unwrap_or_default())?; vec![v; names.len()] } else { names.iter().map(|c| table.numeric(c)).collect::<Result<_>>()? };
    let rows: Vec<Vec<f64>> = blocks.iter().map(|b| b.iter().zip(&columns).map(|(i, c)| c[*i]).collect()).collect();
    let f = friedman(&rows)?;
    let (n, k) = (rows.len(), names.len());
    let what = if p.long { p.value.clone().unwrap_or_default() } else { t!("Valor").to_string() };
    out.subtitle = if p.long { tf!("{} según {}", what, p.condition.clone().unwrap_or_default()) } else { names.join(", ") };
    out.metrics = vec![
        Metric::new("chi2", "χ²", f.statistic),
        Metric::new("df", t!("Grados de libertad"), f.df).format(Nf::Integer),
        p_metric(f.p_value, p.alpha),
        Metric::new("kendall_w", t!("W de Kendall"), f.w),
        Metric::new("n", t!("Sujetos"), n).format(Nf::Integer),
    ];
    let mut summary = ResultTable::new("conditions", t!("Resumen de cada medida"), &[(t!("Medida"), Nf::Auto), ("n", Nf::Integer), (t!("Media"), Nf::Auto), (t!("Mediana"), Nf::Auto), (t!("Rango medio"), Nf::Auto)]);
    let of = |j: usize| rows.iter().map(|r| r[j]).collect::<Vec<_>>();
    for (j, name) in names.iter().enumerate() {
        let v = of(j);
        summary.push(vec![name.as_str().into(), n.into(), mean(&v).into(), median(&v).into(), f.ranks[j].into()]);
    }
    out.tables.push(summary);
    let mut tests = ResultTable::new("tests", t!("Contrastes"), &[(t!("Contraste"), Nf::Auto), (t!("Estadístico"), Nf::Auto), ("gl 1", Nf::Integer), ("gl 2", Nf::Integer), (t!("Valor p"), Nf::PValue)]);
    tests.push(vec![t!("Friedman (χ² con corrección por empates)").into(), f.statistic.into(), f.df.into(), Cell::Null, f.p_value.into()]);
    tests.push(vec![t!("Iman y Davenport (F)").into(), f.f.into(), f.df.into(), (f.df * (n as f64 - 1.0)).into(), f.f_p.into()]);
    out.tables.push(tests);

    // Differences between mean ranks with a normal reference.
    let se = ((k * (k + 1)) as f64 / (6 * n) as f64).sqrt();
    let list: Vec<(usize, usize)> = (0..k).flat_map(|a| (a + 1..k).map(move |b| (a, b))).collect();
    let z: Vec<f64> = list.iter().map(|(a, b)| (f.ranks[*a] - f.ranks[*b]) / se).collect();
    let raw: Vec<f64> = z.iter().map(|z| norm_two_sided(*z)).collect();
    let adjusted = match p.correction {
        PairCorrection::Holm => holm(&raw),
        PairCorrection::Bonferroni => bonferroni(&raw),
        PairCorrection::Nemenyi => z.iter().map(|z| studentized_range_sf(z.abs() * 2f64.sqrt(), k, f64::INFINITY)).collect(),
    };
    let name = p.correction.label();
    let mut post = ResultTable::new("post_hoc", &tf!("Comparaciones por parejas · {}", name), &[(t!("Medida A"), Nf::Auto), (t!("Medida B"), Nf::Auto), (t!("Dif. de rangos medios"), Nf::Auto), ("z", Nf::Auto), (t!("Valor p"), Nf::PValue), (t!("p ajustado"), Nf::PValue), (t!("Significativa"), Nf::Auto)]);
    let mut pairs = vec![];
    for (i, (a, b)) in list.iter().enumerate() {
        let differs = adjusted[i] < p.alpha;
        if differs {
            pairs.push(format!("{} – {}", names[*a], names[*b]));
        }
        post.push(vec![names[*a].as_str().into(), names[*b].as_str().into(), (f.ranks[*a] - f.ranks[*b]).into(), z[i].into(), raw[i].into(), adjusted[i].into(), differs.into()]);
    }
    out.tables.push(post);
    out.charts.push(Chart::new("boxes", tf!("{} por medida", what), ChartData::Box { groups: names.iter().enumerate().map(|(j, name)| box_group(name, &of(j))).collect() }).labels(t!("Medida"), &what));
    out.charts.push(Chart::new("ranks", t!("Rango medio de cada medida"), ChartData::Bar { categories: names.clone(), series: vec![BarSeries::new(t!("Rango medio"), f.ranks.clone())], horizontal: false, stacked: false, markers: vec![Marker::y((k as f64 + 1.0) / 2.0, t!("sin diferencias"))], lines: vec![] }).labels(t!("Medida"), t!("Rango medio")));
    out.interpretation = vec![
        verdict(f.p_value, p.alpha, t!("Al menos una medida tiende a dar valores distintos de las demás"), t!("No hay evidencia de diferencias entre las medidas")),
        tf!("W de Kendall = {}: el acuerdo entre los sujetos al ordenar las medidas es {} (0 es ninguno y 1 total).", num(f.w, 3), size_word(f.w, [0.1, 0.3, 0.5])),
        pair_text(name, &pairs, list.len()),
    ];
    let small = n < 10 && k < 6;
    out.assumptions.push(check("sample_size", t!("Tamaño muestral"), if small { Status::Warn } else { Status::Ok }, if small { tf!("Con {} sujetos y {} medidas, la aproximación χ² es conservadora. La F de Iman y Davenport es más precisa ({}).", n, k, p_value(f.f_p)) } else { tf!("{} sujetos con {} medidas: la aproximación χ² es adecuada.", n, k) }));
    out.assumptions.push(check("blocks", t!("Sujetos independientes"), Status::Ok, t!("Las medidas de un mismo sujeto pueden estar relacionadas, pero cada sujeto debe ser independiente de los demás. Los datos no permiten comprobarlo.").into()));
    Ok(missing)
}

fn proportions(table: &Table, p: &RepeatedParams, out: &mut AnalysisResult) -> Result<usize> {
    let used: Vec<String> = if p.long { p.value.iter().cloned().collect() } else { p.columns.clone() };
    let factors = used.iter().map(|c| table.factor(c)).collect::<Result<Vec<_>>>()?;
    let known = |c: &str, i: usize| Ok(used.iter().position(|u| u == c).is_some_and(|k| factors[k].codes[i].is_some()));
    let (names, blocks, missing) = layout(table, p, &known)?;
    let mut levels: Vec<&String> = factors.iter().flat_map(|f| &f.levels).collect();
    levels.sort();
    levels.dedup();
    let positive = match p.positive.as_ref().filter(|v| !v.is_empty()) {
        Some(v) if !levels.contains(&v) => return Err(StatError::invalid(tf!("Ninguna medida toma el valor «{}».", v))),
        Some(v) => v.clone(),
        None if levels.len() == 2 => levels[1].clone(),
        None => return Err(StatError::invalid(t!("Indica qué valor cuenta como éxito."))),
    };
    let rows: Vec<Vec<bool>> = blocks.iter().map(|b| b.iter().enumerate().map(|(j, i)| { let f = &factors[if p.long { 0 } else { j }]; f.codes[*i].is_some_and(|c| f.levels[c] == positive) }).collect()).collect();
    let (n, k) = (rows.len(), names.len());
    if n < 2 {
        return Err(StatError::insufficient(p.test.label(), 2, n));
    }
    let count = |j: usize| rows.iter().filter(|r| r[j]).count();
    let change = |a: usize, b: usize| mcnemar(rows.iter().filter(|r| r[a] && !r[b]).count(), rows.iter().filter(|r| !r[a] && r[b]).count());
    let level = pct(1.0 - p.alpha, 0);
    out.subtitle = tf!("{} · éxito: {}", names.join(", "), positive);
    let mut summary = ResultTable::new("conditions", t!("Éxitos en cada medida"), &[(t!("Medida"), Nf::Auto), ("n", Nf::Integer), (t!("Éxitos"), Nf::Integer), (t!("Proporción"), Nf::Percent)]);
    for (j, name) in names.iter().enumerate() {
        summary.push(vec![name.as_str().into(), n.into(), count(j).into(), (count(j) as f64 / n as f64).into()]);
    }
    let others = (levels.len() > 2).then(|| tf!("Los valores distintos de «{}» cuentan juntos como fracaso.", positive));
    let bars = Chart::new("proportions", tf!("Porcentaje de «{}» en cada medida", positive), ChartData::Bar { categories: names.clone(), series: vec![BarSeries::new(&positive, (0..k).map(|j| 100.0 * count(j) as f64 / n as f64).collect())], horizontal: false, stacked: false, markers: vec![], lines: vec![] }).labels(t!("Medida"), "%");

    if p.test == RepeatedTest::Mcnemar {
        if k != 2 {
            return Err(StatError::invalid(tf!("McNemar compara dos medidas y hay {}. Con más de dos, usa la Q de Cochran.", k)));
        }
        let m = change(0, 1);
        let (b, c, total) = (m.lost, m.gained, n as f64);
        if b + c == 0.0 {
            return Err(StatError::invalid(t!("Ningún sujeto cambia de una medida a la otra: no hay nada que contrastar.")));
        }
        let how = m.used(p.method);
        let pv = m.p(p.method);
        let (low, high) = paired_limits(b, c, total, p.alpha);
        // Ratio between the changes, from the share of one of them.
        let share = exact_limits(c, b + c, Alternative::TwoSided, p.alpha);
        let odds = |q: f64| if q >= 1.0 { f64::INFINITY } else { q / (1.0 - q) };
        out.metrics = vec![p_metric(pv, p.alpha)];
        match how {
            Exactness::Asymptotic => out.metrics.push(Metric::new("chi2", "χ²", m.corrected.0)),
            Exactness::Uncorrected => out.metrics.push(Metric::new("chi2", "χ²", m.plain.0)),
            _ => {}
        }
        out.metrics.extend([
            Metric::new("difference", t!("Diferencia de proporciones"), (c - b) / total),
            Metric::new("ci_low", &tf!("IC {} inf.", level), low),
            Metric::new("ci_high", &tf!("IC {} sup.", level), high),
            Metric::new("odds_ratio", t!("Razón de cambios"), Some(c / b).filter(|v| v.is_finite())),
            Metric::new("changes", t!("Sujetos que cambian"), b + c).format(Nf::Integer),
        ]);
        let (yes, no) = (format!("{}: {}", names[1], positive), tf!("{}: otro", names[1]));
        let mut cross = ResultTable::new("cross", t!("Sujetos según las dos medidas"), &[("", Nf::Auto), (yes.as_str(), Nf::Integer), (no.as_str(), Nf::Integer), (t!("Total"), Nf::Integer)]);
        let cell = |x: bool, y: bool| rows.iter().filter(|r| r[0] == x && r[1] == y).count();
        for (x, name) in [(true, format!("{}: {}", names[0], positive)), (false, tf!("{}: otro", names[0]))] {
            cross.push(vec![name.into(), cell(x, true).into(), cell(x, false).into(), (cell(x, true) + cell(x, false)).into()]);
        }
        cross.push(vec![t!("Total").into(), count(1).into(), (n - count(1)).into(), n.into()]);
        cross.strong = vec![2];
        out.tables.extend([cross, summary]);
        let mut tests = ResultTable::new("tests", t!("Versiones del contraste"), &[(t!("Contraste"), Nf::Auto), ("χ²", Nf::Auto), (t!("Valor p"), Nf::PValue)]);
        tests.push(vec![t!("Exacto (binomial)").into(), Cell::Null, m.exact.into()]);
        tests.push(vec![t!("Asintótico con corrección de continuidad").into(), m.corrected.0.into(), m.corrected.1.into()]);
        tests.push(vec![t!("Asintótico sin corrección").into(), m.plain.0.into(), m.plain.1.into()]);
        tests.strong = vec![match how { Exactness::Asymptotic => 1, Exactness::Uncorrected => 2, _ => 0 }];
        out.tables.push(tests);
        out.interpretation = vec![
            verdict(pv, p.alpha, &tf!("La proporción de «{}» cambia entre {} y {}", positive, names[0], names[1]), &tf!("No hay evidencia de que la proporción de «{}» cambie entre {} y {}", positive, names[0], names[1])),
            tf!("Pasa del {} al {}: una diferencia de {} puntos (IC {}: {} a {}).", pct(count(0) as f64 / total, 1), pct(count(1) as f64 / total, 1), num(100.0 * (c - b) / total, 1), level, num(100.0 * low, 1), num(100.0 * high, 1)),
            tf!("De los {} sujetos que cambian, {} ganan «{}» y {} lo pierden.", b + c, c, positive, b),
        ];
        if b > 0.0 && c > 0.0 {
            out.interpretation.push(tf!("Razón de cambios {} (IC exacto {}: {} a {}).", num(c / b, 2), level, num(odds(share.0), 2), num(odds(share.1), 2)));
        }
        let few = b + c < 25.0;
        let mut note = check("discordant", t!("Sujetos que cambian"), if few && how != Exactness::Exact { Status::Violated } else { Status::Ok }, if how == Exactness::Exact { t!("El contraste exacto vale con cualquier número de cambios.").to_string() } else if few { tf!("Solo cambian {} sujetos; por debajo de 25 la aproximación χ² no es fiable.", b + c) } else { tf!("Cambian {} sujetos: la aproximación χ² es adecuada.", b + c) });
        note.statistic = Some(b + c);
        if note.status == Status::Violated {
            note.action = Some(QuickAction { label: t!("Usar el contraste exacto").into(), kind: KIND.into(), params: json!({ "method": "exact" }), filter: None });
        }
        out.assumptions.push(note);
        out.charts.push(bars);
        out.interpretation.extend(others);
        return Ok(missing);
    }

    let (q, pv, informative) = cochran_q(&rows)?;
    out.metrics = vec![Metric::new("q", "Q", q), Metric::new("df", t!("Grados de libertad"), k - 1).format(Nf::Integer), p_metric(pv, p.alpha), Metric::new("n", t!("Sujetos"), n).format(Nf::Integer), Metric::new("informative", t!("Sujetos con respuestas distintas"), informative).format(Nf::Integer)];
    out.tables.push(summary);
    let correction = if p.correction == PairCorrection::Bonferroni { PairCorrection::Bonferroni } else { PairCorrection::Holm };
    let list: Vec<(usize, usize)> = (0..k).flat_map(|a| (a + 1..k).map(move |b| (a, b))).collect();
    let all: Vec<Mcnemar> = list.iter().map(|(a, b)| change(*a, *b)).collect();
    let raw: Vec<f64> = all.iter().map(|m| m.p(p.method)).collect();
    let adjusted = if correction == PairCorrection::Holm { holm(&raw) } else { bonferroni(&raw) };
    let name = format!("McNemar ({})", correction.label());
    let mut post = ResultTable::new("post_hoc", &tf!("Comparaciones por parejas · {}", name), &[(t!("Medida A"), Nf::Auto), (t!("Medida B"), Nf::Auto), (t!("Diferencia de proporciones"), Nf::Auto), (t!("Solo en A"), Nf::Integer), (t!("Solo en B"), Nf::Integer), (t!("Valor p"), Nf::PValue), (t!("p ajustado"), Nf::PValue), (t!("Significativa"), Nf::Auto)]);
    let mut pairs = vec![];
    for (i, (a, b)) in list.iter().enumerate() {
        let differs = adjusted[i] < p.alpha;
        if differs {
            pairs.push(format!("{} – {}", names[*a], names[*b]));
        }
        post.push(vec![names[*a].as_str().into(), names[*b].as_str().into(), ((all[i].lost - all[i].gained) / n as f64).into(), all[i].lost.into(), all[i].gained.into(), raw[i].into(), adjusted[i].into(), differs.into()]);
    }
    out.tables.push(post);
    let (best, worst) = (0..k).fold((0, 0), |(a, b), j| (if count(j) > count(a) { j } else { a }, if count(j) < count(b) { j } else { b }));
    out.interpretation = vec![
        verdict(pv, p.alpha, &tf!("La proporción de «{}» no es la misma en todas las medidas", positive), &tf!("No hay evidencia de que la proporción de «{}» cambie entre las medidas", positive)),
        tf!("Va del {} en {} al {} en {}.", pct(count(worst) as f64 / n as f64, 1), names[worst], pct(count(best) as f64 / n as f64, 1), names[best]),
        pair_text(&name, &pairs, list.len()),
    ];
    let enough = informative >= 4 && informative * k >= 24;
    out.assumptions.push(check("sample_size", t!("Tamaño muestral"), if enough { Status::Ok } else { Status::Warn }, tf!("{} sujetos tienen respuestas distintas entre medidas, que son los que informan el contraste. {}", informative, if enough { t!("La aproximación χ² es adecuada.") } else { t!("Son pocos para la aproximación χ²: toma el valor p con cautela.") })));
    out.charts.push(bars);
    out.interpretation.extend(others);
    Ok(missing)
}
