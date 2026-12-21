//! Declarative analyses: parameters in, displayable result out.

use crate::contingency::{chi_square, crosstab, fisher_exact, CrossTab};
use crate::correlation::{correlate, pearson, CorrelationMethod};
use crate::descriptive::{box_group, histogram, iqr_outliers, mean, summarize};
use crate::dist::t_quantile;
use crate::fit::{fit_all, Distribution, Family};
use crate::nonparametric::{dunn, kruskal_wallis, mann_whitney, wilcoxon, Correction, RankTest};
use crate::normality::{dagostino_pearson, jarque_bera, qq_plot, shapiro_wilk};
use crate::{assumptions, means};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;
use stataxis_core::format::{auto, num, p_value, pct};
use stataxis_core::{
    AnalysisResult, AssumptionCheck, Band, BarSeries, Cell, Chart, ChartData, LineSeries, Marker, Metric, Module,
    NumberFormat as Nf, PointSet, QuickAction, Result, ResultTable, Section, StatError, Status, Table,
};

type Groups = Vec<(String, Vec<f64>)>;

fn default_alpha() -> f64 {
    0.05
}

fn check_alpha(alpha: f64) -> Result<()> {
    if alpha > 0.0 && alpha < 0.5 {
        Ok(())
    } else {
        Err(StatError::invalid("El nivel de significación debe estar entre 0 y 0,5."))
    }
}

fn labelled_groups(t: &Table, column: &str, group: Option<&String>) -> Result<Groups> {
    match group {
        Some(g) => {
            let groups = t.grouped(column, g)?;
            if groups.len() > 50 {
                return Err(StatError::invalid(format!(
                    "«{g}» tiene {} grupos; el máximo es 50. Elige una variable categórica.",
                    groups.len()
                )));
            }
            Ok(groups)
        }
        None => Ok(vec![(column.to_string(), t.numeric_clean(column)?)]),
    }
}

// ---------------------------------------------------------------- describe

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct DescribeParams {
    /// Columnas numéricas que se describen.
    pub columns: Vec<String>,
    /// Columna de agrupación opcional.
    #[serde(default)]
    pub group: Option<String>,
}

pub fn describe(t: &Table, p: &DescribeParams) -> Result<AnalysisResult> {
    if p.columns.is_empty() {
        return Err(StatError::invalid("Selecciona al menos una columna numérica."));
    }
    let mut out = AnalysisResult::new(Module::Stats, "Estadística descriptiva");
    out.subtitle = match &p.group {
        Some(g) => format!("{} por {g}", p.columns.join(", ")),
        None => p.columns.join(", "),
    };
    let mut table = ResultTable::new(
        "summary",
        "Resumen descriptivo",
        &[
            ("Variable", Nf::Auto),
            ("Grupo", Nf::Auto),
            ("n", Nf::Integer),
            ("Media", Nf::Auto),
            ("Desv. típica", Nf::Auto),
            ("Error est.", Nf::Auto),
            ("IC 95% inf.", Nf::Auto),
            ("IC 95% sup.", Nf::Auto),
            ("Mín.", Nf::Auto),
            ("Q1", Nf::Auto),
            ("Mediana", Nf::Auto),
            ("Q3", Nf::Auto),
            ("Máx.", Nf::Auto),
            ("Asimetría", Nf::Auto),
            ("Curtosis", Nf::Auto),
            ("CV", Nf::Percent),
            ("Atípicos", Nf::Integer),
        ],
    );
    for (ci, column) in p.columns.iter().enumerate() {
        let groups = labelled_groups(t, column, p.group.as_ref())?;
        let mut boxes = Vec::new();
        for (name, values) in &groups {
            if values.is_empty() {
                return Err(StatError::insufficient(format!("describir «{column}»"), 1, 0));
            }
            let s = summarize(values);
            table.push(vec![
                column.as_str().into(),
                if p.group.is_some() { name.as_str().into() } else { "Total".into() },
                s.n.into(),
                s.mean.into(),
                s.std.into(),
                s.se.into(),
                s.ci_low.into(),
                s.ci_high.into(),
                s.min.into(),
                s.q1.into(),
                s.median.into(),
                s.q3.into(),
                s.max.into(),
                s.skewness.into(),
                s.kurtosis.into(),
                s.cv.into(),
                iqr_outliers(values).into(),
            ]);
            boxes.push(box_group(name, values));
        }
        let all = t.numeric_clean(column)?;
        let s = summarize(&all);
        if ci == 0 {
            let missing = t.n_rows() - all.len();
            out.metrics = vec![
                Metric::new("n", "Observaciones", s.n).format(Nf::Integer),
                Metric::new("mean", "Media", s.mean),
                Metric::new("median", "Mediana", s.median),
                Metric::new("std", "Desv. típica", s.std),
                Metric::new("skewness", "Asimetría", s.skewness),
                Metric::new("missing", "Ausentes", missing).format(Nf::Integer),
            ];
        }
        out.interpretation.push(describe_text(column, &s, &all));
        if p.group.is_some() && groups.len() > 1 {
            let by_mean = |a: &&(String, Vec<f64>), b: &&(String, Vec<f64>)| mean(&a.1).total_cmp(&mean(&b.1));
            if let (Some(lo), Some(hi)) = (groups.iter().min_by(by_mean), groups.iter().max_by(by_mean)) {
                out.interpretation.push(format!(
                    "La media de {column} va de {} en «{}» a {} en «{}».",
                    auto(mean(&lo.1)),
                    lo.0,
                    auto(mean(&hi.1)),
                    hi.0
                ));
            }
        }
        if ci < 6 {
            let (edges, counts) = histogram(&all, None);
            out.charts.push(
                Chart::new(
                    &format!("hist_{ci}"),
                    format!("Distribución de {column}"),
                    ChartData::Histogram {
                        edges,
                        counts,
                        lines: vec![],
                        markers: vec![Marker::x(s.mean, "Media"), Marker::x(s.median, "Mediana")],
                    },
                )
                .labels(column, "Frecuencia"),
            );
            out.charts.push(
                Chart::new(&format!("box_{ci}"), format!("Diagrama de caja de {column}"), ChartData::Box { groups: boxes })
                    .labels(p.group.as_deref().unwrap_or(""), column),
            );
        }
    }
    out.tables.push(table);
    Ok(out)
}

fn describe_text(column: &str, s: &crate::descriptive::Summary, values: &[f64]) -> String {
    let form = if !s.skewness.is_finite() {
        "sin variabilidad suficiente para valorar su forma"
    } else if s.skewness.abs() < 0.5 {
        "aproximadamente simétrica"
    } else if s.skewness > 0.0 {
        "asimétrica hacia la derecha (cola de valores altos)"
    } else {
        "asimétrica hacia la izquierda (cola de valores bajos)"
    };
    let outliers = iqr_outliers(values);
    let mut text = format!(
        "{column}: media {} y mediana {}; distribución {form}.",
        auto(s.mean),
        auto(s.median)
    );
    if outliers > 0 {
        text.push_str(&format!(
            " Hay {outliers} valores atípicos según la regla 1,5·IQR ({}).",
            pct(outliers as f64 / s.n as f64, 1)
        ));
    }
    text
}

// ---------------------------------------------------------------- normality

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct NormalityParams {
    /// Columna numérica.
    pub column: String,
    /// Columna de agrupación opcional.
    #[serde(default)]
    pub group: Option<String>,
    #[serde(default = "default_alpha")]
    pub alpha: f64,
}

pub fn normality(t: &Table, p: &NormalityParams) -> Result<AnalysisResult> {
    check_alpha(p.alpha)?;
    let groups = labelled_groups(t, &p.column, p.group.as_ref())?;
    let mut out = AnalysisResult::new(Module::Stats, format!("Normalidad de {}", p.column));
    let mut table = ResultTable::new(
        "normality",
        "Contrastes de normalidad",
        &[("Grupo", Nf::Auto), ("Contraste", Nf::Auto), ("n", Nf::Integer), ("Estadístico", Nf::Auto), ("Valor p", Nf::PValue), ("Conclusión", Nf::Auto)],
    );
    let mut first_error = None;
    for (gi, (name, v)) in groups.iter().enumerate() {
        let tests = [
            ("Shapiro-Wilk", shapiro_wilk(v)),
            ("Jarque-Bera", jarque_bera(v)),
            ("D'Agostino-Pearson", dagostino_pearson(v)),
        ];
        let mut any = false;
        for (label, r) in tests {
            match r {
                Ok(r) => {
                    any = true;
                    if out.metrics.len() < 4 {
                        out.metrics.push(
                            Metric::new(
                                &format!("p_{}_{gi}", label.to_lowercase().replace(['-', '\'', ' '], "_")),
                                &if groups.len() > 1 { format!("p {label} · {name}") } else { format!("p {label}") },
                                r.p_value,
                            )
                            .format(Nf::PValue)
                            .tone(if r.p_value < p.alpha { Status::Violated } else { Status::Ok }),
                        );
                    }
                    table.push(vec![
                        name.as_str().into(),
                        label.into(),
                        v.len().into(),
                        r.statistic.into(),
                        r.p_value.into(),
                        if r.p_value < p.alpha { "Se rechaza la normalidad" } else { "Compatible con la normalidad" }.into(),
                    ]);
                }
                Err(e) => {
                    first_error.get_or_insert(e);
                }
            }
        }
        if any && gi < 6 {
            let q = qq_plot(v);
            let mut line = LineSeries::new("Referencia", &q.theoretical, &q.line);
            line.style = stataxis_core::LineStyle::Dashed;
            out.charts.push(
                Chart::new(
                    &format!("qq_{gi}"),
                    format!("QQ-plot · {name}"),
                    ChartData::Scatter {
                        points: vec![PointSet::new(name, &q.theoretical, &q.sample)],
                        lines: vec![line],
                        bands: vec![Band::new("Banda 95%", &q.theoretical, &q.lower, &q.upper)],
                        markers: vec![],
                        vectors: vec![],
                    },
                )
                .labels("Cuantiles normales teóricos", "Cuantiles observados"),
            );
            out.charts.push(fitted_histogram(
                &format!("hist_{gi}"),
                &format!("Histograma y curva normal · {name}"),
                v,
                &[("Normal ajustada", crate::fit::fit_family(v, Family::Normal).ok())],
                &p.column,
            ));
        }
    }
    if table.rows.is_empty() {
        return Err(first_error.unwrap_or_else(|| StatError::insufficient("los contrastes de normalidad", 3, 0)));
    }
    out.tables.push(table);
    let check = assumptions::normality(&groups, p.alpha, None);
    out.interpretation.push(check.explanation.clone());
    out.assumptions = vec![check, assumptions::sample_size(&groups)];
    Ok(out)
}

fn fitted_histogram(id: &str, title: &str, v: &[f64], fits: &[(&str, Option<Distribution>)], x_label: &str) -> Chart {
    let (edges, counts) = histogram(v, None);
    let (lo, hi) = (edges[0], edges[edges.len() - 1]);
    let scale = v.len() as f64 * (edges[1] - edges[0]);
    let x: Vec<f64> = (0..=200).map(|i| lo + (hi - lo) * f64::from(i) / 200.0).collect();
    let lines = fits
        .iter()
        .filter_map(|(name, d)| {
            let d = (*d)?;
            let y: Vec<f64> = x.iter().map(|x| d.pdf(*x) * scale).collect();
            Some(LineSeries::new(name, &x, &y))
        })
        .collect();
    Chart::new(id, title, ChartData::Histogram { edges, counts, lines, markers: vec![] }).labels(x_label, "Frecuencia")
}

// ---------------------------------------------------------------- fit

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct FitParams {
    /// Columna numérica a la que se ajustan las distribuciones.
    pub column: String,
    /// Familias candidatas; vacío para probar todas.
    #[serde(default)]
    pub families: Vec<Family>,
}

pub fn fit_distribution(t: &Table, p: &FitParams) -> Result<AnalysisResult> {
    let v = t.numeric_clean(&p.column)?;
    let families = if p.families.is_empty() { &Family::ALL[..] } else { &p.families[..] };
    let fits = fit_all(&v, families)?;
    let best = &fits[0];
    let mut out = AnalysisResult::new(Module::Stats, format!("Ajuste de distribuciones · {}", p.column));
    let name = best.distribution.family().label();
    out.metrics = vec![
        Metric::new("best_family", "Mejor ajuste (AIC)", name),
        Metric::new("aic", "AIC", best.aic),
        Metric::new("bic", "BIC", best.bic),
        Metric::new("ks", "KS", best.ks),
        Metric::new("ks_p", "p KS", best.ks_p_value)
            .format(Nf::PValue)
            .tone(if best.ks_p_value < 0.05 { Status::Warn } else { Status::Ok }),
        Metric::new("ad", "Anderson-Darling", best.anderson_darling),
    ];
    let mut table = ResultTable::new(
        "fits",
        "Clasificación de ajustes",
        &[
            ("Distribución", Nf::Auto),
            ("Parámetros", Nf::Auto),
            ("Log-verosimilitud", Nf::Auto),
            ("AIC", Nf::Auto),
            ("ΔAIC", Nf::Auto),
            ("BIC", Nf::Auto),
            ("KS", Nf::Auto),
            ("p KS", Nf::PValue),
            ("A²", Nf::Auto),
        ],
    );
    for f in &fits {
        table.push(vec![
            f.distribution.family().label().into(),
            f.distribution.describe().into(),
            f.log_likelihood.into(),
            f.aic.into(),
            (f.aic - best.aic).into(),
            f.bic.into(),
            f.ks.into(),
            f.ks_p_value.into(),
            f.anderson_darling.into(),
        ]);
    }
    out.tables.push(table);
    let top: Vec<(&str, Option<Distribution>)> = fits
        .iter()
        .take(3)
        .map(|f| (f.distribution.family().label(), Some(f.distribution)))
        .collect();
    out.charts.push(fitted_histogram("fit", "Datos y densidades ajustadas", &v, &top, &p.column));
    let n = v.len();
    let s = crate::descriptive::sorted(&v);
    let q: Vec<f64> = (0..n).map(|i| best.distribution.quantile((i as f64 + 0.5) / n as f64)).collect();
    let ends = [q[0].min(s[0]), q[n - 1].max(s[n - 1])];
    out.charts.push(
        Chart::new(
            "qq",
            format!("QQ-plot frente a {name}"),
            ChartData::Scatter {
                points: vec![PointSet::new(&p.column, &q, &s)],
                lines: vec![LineSeries::new("Identidad", &ends, &ends).dashed()],
                bands: vec![],
                markers: vec![],
                vectors: vec![],
            },
        )
        .labels("Cuantiles teóricos", "Cuantiles observados")
        .section(Section::Diagnostics),
    );
    out.interpretation.push(format!(
        "La distribución {name} ({}) ofrece el menor AIC entre las {} candidatas compatibles.",
        best.distribution.describe(),
        fits.len()
    ));
    if let Some(second) = fits.get(1) {
        let d = second.aic - best.aic;
        out.interpretation.push(if d < 2.0 {
            format!(
                "{} es prácticamente equivalente (ΔAIC = {}): elige según el significado de la variable.",
                second.distribution.family().label(),
                num(d, 2)
            )
        } else {
            format!("La segunda opción, {}, queda a ΔAIC = {}.", second.distribution.family().label(), num(d, 1))
        });
    }
    out.interpretation.push(format!(
        "Kolmogorov-Smirnov: {}. El valor p es orientativo porque los parámetros se estimaron con los mismos datos.",
        p_value(best.ks_p_value)
    ));
    out.payload = json!({ "fits": fits });
    Ok(out)
}

// ---------------------------------------------------------------- hypothesis tests

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TestKind {
    /// Elige el contraste según el número de grupos y los supuestos.
    Auto,
    TStudent,
    TWelch,
    TPaired,
    Anova,
    AnovaWelch,
    MannWhitney,
    Wilcoxon,
    KruskalWallis,
    ChiSquare,
    FisherExact,
}

impl TestKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Automático",
            Self::TStudent => "t de Student",
            Self::TWelch => "t de Welch",
            Self::TPaired => "t pareado",
            Self::Anova => "ANOVA de una vía",
            Self::AnovaWelch => "ANOVA de Welch",
            Self::MannWhitney => "Mann-Whitney U",
            Self::Wilcoxon => "Wilcoxon de rangos con signo",
            Self::KruskalWallis => "Kruskal-Wallis",
            Self::ChiSquare => "Chi-cuadrado de independencia",
            Self::FisherExact => "Test exacto de Fisher",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct HypothesisParams {
    pub test: TestKind,
    /// Variable de respuesta (o variable de filas en contingencia).
    pub value: String,
    /// Columna que define los grupos (o las columnas de la tabla en contingencia).
    #[serde(default)]
    pub group: Option<String>,
    /// Segunda medida numérica para contrastes pareados.
    #[serde(default)]
    pub second: Option<String>,
    /// Niveles que se comparan cuando el factor tiene más de dos.
    #[serde(default)]
    pub levels: Vec<String>,
    #[serde(default = "default_alpha")]
    pub alpha: f64,
    /// Corrección de Dunn tras Kruskal-Wallis.
    #[serde(default)]
    pub correction: Correction,
}

pub fn hypothesis_test(t: &Table, p: &HypothesisParams) -> Result<AnalysisResult> {
    check_alpha(p.alpha)?;
    match p.test {
        TestKind::ChiSquare | TestKind::FisherExact => return contingency(t, p),
        TestKind::TPaired | TestKind::Wilcoxon => return paired(t, p),
        TestKind::Auto if p.second.is_some() => {
            let (a, b) = paired_values(t, p)?;
            let d: Vec<f64> = a.iter().zip(&b).map(|(x, y)| x - y).collect();
            let c = assumptions::normality(&[("diferencias".into(), d)], p.alpha, None);
            let test = if c.status == Status::Violated { TestKind::Wilcoxon } else { TestKind::TPaired };
            return paired(t, &HypothesisParams { test, ..p.clone() });
        }
        TestKind::Auto if t.numeric(&p.value).is_err() => {
            return contingency(t, &HypothesisParams { test: TestKind::ChiSquare, ..p.clone() });
        }
        _ => {}
    }
    let group = p
        .group
        .as_ref()
        .ok_or_else(|| StatError::invalid("Indica la columna que define los grupos."))?;
    let mut groups = labelled_groups(t, &p.value, Some(group))?;
    if !p.levels.is_empty() {
        for l in &p.levels {
            if !groups.iter().any(|g| g.0 == *l) {
                return Err(StatError::invalid(format!("«{l}» no es un nivel de «{group}» con datos.")));
            }
        }
        groups.retain(|g| p.levels.contains(&g.0));
    }
    if groups.len() < 2 {
        return Err(StatError::invalid(format!("«{group}» debe tener al menos dos grupos con datos.")));
    }
    let two = groups.len() == 2;
    let mut p = p.clone();
    if p.test == TestKind::Auto {
        let normal = assumptions::normality(&groups, p.alpha, None).status != Status::Violated;
        let equal = assumptions::homoscedasticity(&groups, p.alpha, None).status != Status::Violated;
        p.test = match (two, normal, equal) {
            (true, false, _) => TestKind::MannWhitney,
            (true, true, true) => TestKind::TStudent,
            (true, true, false) => TestKind::TWelch,
            (false, false, _) => TestKind::KruskalWallis,
            (false, true, true) => TestKind::Anova,
            (false, true, false) => TestKind::AnovaWelch,
        };
    }
    if !two && matches!(p.test, TestKind::TStudent | TestKind::TWelch | TestKind::MannWhitney) {
        return Err(StatError::invalid(format!(
            "{} compara dos grupos y «{group}» tiene {}. Elige dos niveles o usa ANOVA / Kruskal-Wallis.",
            p.test.label(),
            groups.len()
        )));
    }
    let mut out = AnalysisResult::new(Module::Stats, p.test.label());
    out.subtitle = format!("{} según {group}", p.value);
    out.assumptions = group_assumptions(t, &p, group, &groups, two)?;
    group_summary(&mut out, &groups, group, &p.value);
    match p.test {
        TestKind::TStudent | TestKind::TWelch => independent_t(&mut out, &p, &groups)?,
        TestKind::MannWhitney => rank_two(&mut out, &p, &groups)?,
        TestKind::Anova | TestKind::AnovaWelch => anova(&mut out, &p, &groups)?,
        _ => kruskal(&mut out, &p, &groups)?,
    }
    out.payload = json!({ "resolved_test": p.test });
    Ok(out)
}

fn switch(test: TestKind) -> Option<QuickAction> {
    Some(QuickAction {
        label: format!("Ejecutar {}", test.label()),
        kind: "stats.hypothesis_test".into(),
        params: json!({ "test": test }),
    })
}

fn group_assumptions(t: &Table, p: &HypothesisParams, group: &str, groups: &Groups, two: bool) -> Result<Vec<AssumptionCheck>> {
    // Within-group residuals in the original row order.
    let factor = t.factor(group)?;
    let means: Vec<Option<f64>> = factor
        .levels
        .iter()
        .map(|l| groups.iter().find(|g| g.0 == *l).map(|g| mean(&g.1)))
        .collect();
    let residuals: Vec<f64> = t
        .numeric(&p.value)?
        .iter()
        .zip(&factor.codes)
        .filter_map(|(v, c)| Some(v - means[(*c)?]?))
        .filter(|v| v.is_finite())
        .collect();
    let mut checks = Vec::new();
    let rank = if two { TestKind::MannWhitney } else { TestKind::KruskalWallis };
    let welch = if two { TestKind::TWelch } else { TestKind::AnovaWelch };
    match p.test {
        TestKind::TStudent | TestKind::Anova => {
            checks.push(assumptions::normality(groups, p.alpha, switch(rank)));
            checks.push(assumptions::homoscedasticity(groups, p.alpha, switch(welch)));
        }
        TestKind::TWelch | TestKind::AnovaWelch => {
            checks.push(assumptions::normality(groups, p.alpha, switch(rank)));
        }
        _ => {
            let mut c = assumptions::homoscedasticity(groups, p.alpha, None);
            if c.status == Status::Violated {
                c.status = Status::Warn;
                c.name = "Forma similar".into();
                c.explanation = "Los grupos tienen dispersiones distintas: el contraste por rangos sigue siendo válido, pero compara distribuciones completas y no solo medianas.".into();
            }
            checks.push(c);
        }
    }
    checks.push(assumptions::independence(&residuals));
    checks.push(assumptions::sample_size(groups));
    Ok(checks)
}

fn group_summary(out: &mut AnalysisResult, groups: &Groups, group: &str, value: &str) {
    let mut table = ResultTable::new(
        "groups",
        "Resumen por grupo",
        &[("Grupo", Nf::Auto), ("n", Nf::Integer), ("Media", Nf::Auto), ("Desv. típica", Nf::Auto), ("Mediana", Nf::Auto), ("IQR", Nf::Auto), ("IC 95% inf.", Nf::Auto), ("IC 95% sup.", Nf::Auto)],
    );
    let mut boxes = Vec::new();
    for (name, v) in groups {
        let s = summarize(v);
        table.push(vec![name.as_str().into(), s.n.into(), s.mean.into(), s.std.into(), s.median.into(), s.iqr.into(), s.ci_low.into(), s.ci_high.into()]);
        boxes.push(box_group(name, v));
    }
    out.tables.push(table);
    out.charts
        .push(Chart::new("boxes", format!("{value} por grupo"), ChartData::Box { groups: boxes }).labels(group, value));
    for (i, (name, v)) in groups.iter().enumerate().filter(|(_, g)| g.1.len() > 2).take(4) {
        let q = qq_plot(v);
        out.charts.push(
            Chart::new(
                &format!("qq_{i}"),
                format!("QQ-plot · {name}"),
                ChartData::Scatter {
                    points: vec![PointSet::new(name, &q.theoretical, &q.sample)],
                    lines: vec![LineSeries::new("Referencia", &q.theoretical, &q.line).dashed()],
                    bands: vec![Band::new("Banda 95%", &q.theoretical, &q.lower, &q.upper)],
                    markers: vec![],
                    vectors: vec![],
                },
            )
            .labels("Cuantiles teóricos", "Cuantiles observados")
            .section(Section::Diagnostics),
        );
    }
}

fn p_metric(p: f64, alpha: f64) -> Metric {
    Metric::new("p_value", "Valor p", p)
        .format(Nf::PValue)
        .tone(if p < alpha { Status::Ok } else { Status::Warn })
}

fn verdict(p: f64, alpha: f64, yes: &str, no: &str) -> String {
    if p < alpha {
        format!("{yes} ({}, por debajo de α = {}).", p_value(p), num(alpha, 2))
    } else {
        format!(
            "{no} ({}, no inferior a α = {}). La falta de significación no demuestra que sean iguales.",
            p_value(p),
            num(alpha, 2)
        )
    }
}

fn size_word(v: f64, cuts: [f64; 3]) -> &'static str {
    let a = v.abs();
    if a < cuts[0] {
        "despreciable"
    } else if a < cuts[1] {
        "pequeño"
    } else if a < cuts[2] {
        "mediano"
    } else {
        "grande"
    }
}

fn t_metrics(out: &mut AnalysisResult, r: &means::TTest, alpha: f64) {
    out.metrics = vec![
        Metric::new("t", "Estadístico t", r.t),
        Metric::new("df", "Grados de libertad", r.df),
        p_metric(r.p_value, alpha),
        Metric::new("difference", "Diferencia de medias", r.difference),
        Metric::new("ci_low", &format!("IC {} inf.", pct(1.0 - alpha, 0)), r.ci_low),
        Metric::new("ci_high", &format!("IC {} sup.", pct(1.0 - alpha, 0)), r.ci_high),
        Metric::new("cohens_d", "d de Cohen", r.cohens_d),
        Metric::new("hedges_g", "g de Hedges", r.hedges_g),
    ];
}

fn independent_t(out: &mut AnalysisResult, p: &HypothesisParams, g: &Groups) -> Result<()> {
    let r = means::t_test(&g[0].1, &g[1].1, p.test == TestKind::TWelch, p.alpha)?;
    t_metrics(out, &r, p.alpha);
    out.interpretation = vec![
        verdict(
            r.p_value,
            p.alpha,
            &format!("La media de {} difiere entre «{}» y «{}»", p.value, g[0].0, g[1].0),
            &format!("No hay evidencia de diferencia de medias entre «{}» y «{}»", g[0].0, g[1].0),
        ),
        format!(
            "Diferencia estimada: {} (IC {}: {} a {}). Tamaño del efecto {} (g = {}).",
            auto(r.difference),
            pct(1.0 - p.alpha, 0),
            auto(r.ci_low),
            auto(r.ci_high),
            size_word(r.hedges_g, [0.2, 0.5, 0.8]),
            num(r.hedges_g, 2)
        ),
    ];
    Ok(())
}

fn rank_metrics(out: &mut AnalysisResult, r: &RankTest, name: &str, alpha: f64) {
    out.metrics = vec![
        Metric::new("statistic", name, r.statistic),
        Metric::new("z", "z", r.z),
        p_metric(r.p_value, alpha),
        Metric::new("rank_biserial", "r rango-biserial", r.effect),
        Metric::new("median_difference", "Diferencia de medianas", r.median_difference),
        Metric::new("method", "Cálculo de p", if r.exact { "Exacto" } else { "Asintótico" }),
    ];
}

fn rank_two(out: &mut AnalysisResult, p: &HypothesisParams, g: &Groups) -> Result<()> {
    let r = mann_whitney(&g[0].1, &g[1].1)?;
    rank_metrics(out, &r, "U", p.alpha);
    out.interpretation = vec![
        verdict(
            r.p_value,
            p.alpha,
            &format!("Los valores de {} tienden a ser {} en «{}» que en «{}»", p.value, if r.effect > 0.0 { "mayores" } else { "menores" }, g[0].0, g[1].0),
            &format!("No hay evidencia de que «{}» y «{}» sigan distribuciones distintas", g[0].0, g[1].0),
        ),
        format!(
            "Al tomar un valor al azar de cada grupo, el de «{}» es mayor en el {} de los casos (los empates cuentan la mitad). Tamaño del efecto {} (r = {}).",
            g[0].0,
            pct((r.effect + 1.0) / 2.0, 1),
            size_word(r.effect, [0.1, 0.3, 0.5]),
            num(r.effect, 2)
        ),
    ];
    Ok(())
}

fn anova(out: &mut AnalysisResult, p: &HypothesisParams, g: &Groups) -> Result<()> {
    let welch = p.test == TestKind::AnovaWelch;
    let a = means::anova(g)?;
    let (f, df1, df2, pv) = if welch {
        means::welch_anova(g)?
    } else {
        (a.f, a.df_between, a.df_within, a.p_value)
    };
    out.metrics = vec![
        Metric::new("f", "Estadístico F", f),
        Metric::new("df1", "gl entre", df1),
        Metric::new("df2", "gl dentro", df2),
        p_metric(pv, p.alpha),
        Metric::new("eta_squared", "η²", a.eta_squared),
        Metric::new("omega_squared", "ω²", a.omega_squared),
    ];
    if !welch {
        let mut table = ResultTable::new(
            "anova",
            "Tabla ANOVA",
            &[("Fuente", Nf::Auto), ("Suma de cuadrados", Nf::Auto), ("gl", Nf::Integer), ("Media cuadrática", Nf::Auto), ("F", Nf::Auto), ("Valor p", Nf::PValue)],
        );
        table.push(vec!["Entre grupos".into(), a.ss_between.into(), a.df_between.into(), (a.ss_between / a.df_between).into(), a.f.into(), a.p_value.into()]);
        table.push(vec!["Dentro de los grupos".into(), a.ss_within.into(), a.df_within.into(), a.ms_within.into(), Cell::Null, Cell::Null]);
        table.push(vec!["Total".into(), (a.ss_between + a.ss_within).into(), (a.df_between + a.df_within).into(), Cell::Null, Cell::Null, Cell::Null]);
        out.tables.push(table);
    }
    let post = means::tukey_hsd(g, welch, p.alpha)?;
    let name = if welch { "Games-Howell" } else { "Tukey HSD" };
    let mut table = ResultTable::new(
        "post_hoc",
        &format!("Comparaciones múltiples · {name}"),
        &[("Grupo A", Nf::Auto), ("Grupo B", Nf::Auto), ("Diferencia", Nf::Auto), ("IC inf.", Nf::Auto), ("IC sup.", Nf::Auto), ("q", Nf::Auto), ("p ajustado", Nf::PValue), ("Significativa", Nf::Auto)],
    );
    for c in &post {
        table.push(vec![c.a.as_str().into(), c.b.as_str().into(), c.difference.into(), c.ci_low.into(), c.ci_high.into(), c.statistic.into(), c.p_adjusted.into(), (c.p_adjusted < p.alpha).into()]);
    }
    out.tables.push(table);
    let pairs: Vec<String> = post
        .iter()
        .filter(|c| c.p_adjusted < p.alpha)
        .map(|c| format!("{} – {}", c.a, c.b))
        .collect();
    out.interpretation = vec![
        verdict(
            pv,
            p.alpha,
            &format!("Al menos un grupo tiene una media de {} distinta", p.value),
            &format!("No hay evidencia de que las medias de {} difieran entre grupos", p.value),
        ),
        format!(
            "El factor explica el {} de la variabilidad (η²); el efecto es {}.",
            pct(a.eta_squared, 1),
            size_word(a.eta_squared, [0.01, 0.06, 0.14])
        ),
        post_text(name, &pairs, post.len()),
    ];
    Ok(())
}

fn post_text(name: &str, pairs: &[String], total: usize) -> String {
    if pairs.is_empty() {
        format!("{name} no encuentra ningún par de grupos significativamente distinto.")
    } else {
        let shown = pairs.iter().take(8).cloned().collect::<Vec<_>>().join("; ");
        let more = if pairs.len() > 8 { "; y otros" } else { "" };
        format!("{name}: {} de {total} pares difieren ({shown}{more}).", pairs.len())
    }
}

fn kruskal(out: &mut AnalysisResult, p: &HypothesisParams, g: &Groups) -> Result<()> {
    let k = kruskal_wallis(g)?;
    out.metrics = vec![
        Metric::new("h", "Estadístico H", k.h),
        Metric::new("df", "Grados de libertad", k.df).format(Nf::Integer),
        p_metric(k.p_value, p.alpha),
        Metric::new("epsilon_squared", "ε²", k.epsilon_squared),
    ];
    let post = dunn(g, p.correction)?;
    let name = match p.correction {
        Correction::Holm => "Dunn (Holm)",
        Correction::Bonferroni => "Dunn (Bonferroni)",
    };
    let mut table = ResultTable::new(
        "post_hoc",
        &format!("Comparaciones múltiples · {name}"),
        &[("Grupo A", Nf::Auto), ("Grupo B", Nf::Auto), ("Dif. de rangos medios", Nf::Auto), ("z", Nf::Auto), ("Valor p", Nf::PValue), ("p ajustado", Nf::PValue), ("Significativa", Nf::Auto)],
    );
    for c in &post {
        table.push(vec![c.a.as_str().into(), c.b.as_str().into(), c.rank_difference.into(), c.z.into(), c.p_value.into(), c.p_adjusted.into(), (c.p_adjusted < p.alpha).into()]);
    }
    out.tables.push(table);
    let pairs: Vec<String> = post.iter().filter(|c| c.p_adjusted < p.alpha).map(|c| format!("{} – {}", c.a, c.b)).collect();
    out.interpretation = vec![
        verdict(
            k.p_value,
            p.alpha,
            &format!("La distribución de {} difiere en al menos un grupo", p.value),
            &format!("No hay evidencia de que {} se distribuya de forma distinta entre grupos", p.value),
        ),
        format!("Tamaño del efecto {} (ε² = {}).", size_word(k.epsilon_squared, [0.01, 0.08, 0.26]), num(k.epsilon_squared, 3)),
        post_text(name, &pairs, post.len()),
    ];
    Ok(())
}

fn paired_values(t: &Table, p: &HypothesisParams) -> Result<(Vec<f64>, Vec<f64>)> {
    let second = p
        .second
        .as_ref()
        .ok_or_else(|| StatError::invalid("Los contrastes pareados necesitan una segunda columna numérica."))?;
    let mut c = t.complete_numeric(&[p.value.clone(), second.clone()])?;
    let b = c.pop().unwrap_or_default();
    Ok((c.pop().unwrap_or_default(), b))
}

fn paired(t: &Table, p: &HypothesisParams) -> Result<AnalysisResult> {
    let (a, b) = paired_values(t, p)?;
    let second = p.second.clone().unwrap_or_default();
    let d: Vec<f64> = a.iter().zip(&b).map(|(x, y)| x - y).collect();
    let mut out = AnalysisResult::new(Module::Stats, p.test.label());
    out.subtitle = format!("{} frente a {second}", p.value);
    let groups = vec![(p.value.clone(), a.clone()), (second.clone(), b.clone())];
    let diffs = vec![("Diferencias".to_string(), d.clone())];
    group_summary(&mut out, &groups, "Medida", "Valor");
    out.charts.retain(|c| !c.id.starts_with("qq"));
    if p.test == TestKind::TPaired {
        let r = means::paired_t_test(&a, &b, p.alpha)?;
        t_metrics(&mut out, &r, p.alpha);
        out.interpretation = vec![
            verdict(
                r.p_value,
                p.alpha,
                &format!("{} y {second} difieren en promedio dentro de cada par", p.value),
                &format!("No hay evidencia de un cambio medio entre {} y {second}", p.value),
            ),
            format!(
                "Cambio medio: {} (IC {}: {} a {}); efecto {} (d = {}).",
                auto(r.difference),
                pct(1.0 - p.alpha, 0),
                auto(r.ci_low),
                auto(r.ci_high),
                size_word(r.cohens_d, [0.2, 0.5, 0.8]),
                num(r.cohens_d, 2)
            ),
        ];
        out.assumptions.push(assumptions::normality(&diffs, p.alpha, switch(TestKind::Wilcoxon)));
    } else {
        let r = wilcoxon(&a, &b)?;
        rank_metrics(&mut out, &r, "W", p.alpha);
        out.interpretation = vec![
            verdict(
                r.p_value,
                p.alpha,
                &format!("{} tiende a ser {} que {second} dentro de cada par", p.value, if r.effect > 0.0 { "mayor" } else { "menor" }),
                &format!("No hay evidencia de un desplazamiento entre {} y {second}", p.value),
            ),
            format!("Tamaño del efecto {} (r = {}).", size_word(r.effect, [0.1, 0.3, 0.5]), num(r.effect, 2)),
        ];
    }
    out.assumptions.push(assumptions::independence(&d));
    out.assumptions.push(assumptions::sample_size(&diffs));
    out.charts.push(fitted_histogram("differences", "Distribución de las diferencias", &d, &[], "Diferencia"));
    out.payload = json!({ "resolved_test": p.test });
    Ok(out)
}

fn contingency(t: &Table, p: &HypothesisParams) -> Result<AnalysisResult> {
    let col = p
        .group
        .as_ref()
        .or(p.second.as_ref())
        .ok_or_else(|| StatError::invalid("Indica la segunda variable categórica."))?;
    let tab = crosstab(&t.factor(&p.value)?, &t.factor(col)?)?;
    let c = chi_square(&tab.counts)?;
    let mut out = AnalysisResult::new(Module::Stats, p.test.label());
    out.subtitle = format!("{} × {col}", p.value);
    let square = tab.rows.len() == 2 && tab.cols.len() == 2;
    let pv = if p.test == TestKind::FisherExact {
        let f = fisher_exact(&tab.counts)?;
        out.metrics = vec![
            p_metric(f.p_value, p.alpha),
            Metric::new("odds_ratio", "Odds ratio", f.odds_ratio),
            Metric::new("ci_low", "IC 95% inf.", f.ci_low),
            Metric::new("ci_high", "IC 95% sup.", f.ci_high),
            Metric::new("phi", "φ", c.phi),
        ];
        f.p_value
    } else {
        out.metrics = vec![
            Metric::new("chi2", "χ²", c.statistic),
            Metric::new("df", "Grados de libertad", c.df).format(Nf::Integer),
            p_metric(c.p_value, p.alpha),
            Metric::new("cramers_v", "V de Cramér", c.cramers_v),
        ];
        if square {
            out.metrics.push(Metric::new("phi", "φ", c.phi));
        }
        c.p_value
    };
    let status = if c.min_expected < 1.0 || c.low_expected_share > 0.2 {
        Status::Violated
    } else if c.low_expected_share > 0.0 {
        Status::Warn
    } else {
        Status::Ok
    };
    let fisher = p.test == TestKind::FisherExact;
    out.assumptions.push(AssumptionCheck {
        key: "expected_counts".into(),
        name: "Frecuencias esperadas".into(),
        status: if fisher { Status::Ok } else { status },
        statistic: Some(c.min_expected),
        p_value: None,
        explanation: if fisher {
            "El test exacto de Fisher no exige frecuencias esperadas mínimas.".into()
        } else {
            format!(
                "Frecuencia esperada mínima {}; el {} de las celdas queda por debajo de 5.{}",
                num(c.min_expected, 1),
                pct(c.low_expected_share, 0),
                match status {
                    Status::Ok => "",
                    Status::Warn => " La aproximación es aceptable.",
                    Status::Violated if square => " La aproximación χ² no es fiable.",
                    Status::Violated => " La aproximación χ² no es fiable: agrupa las categorías poco frecuentes.",
                }
            )
        },
        action: (!fisher && square && status == Status::Violated).then(|| switch(TestKind::FisherExact)).flatten(),
    });
    let v = c.cramers_v;
    out.interpretation = vec![
        verdict(
            pv,
            p.alpha,
            &format!("{} y {col} están asociadas", p.value),
            &format!("No hay evidencia de asociación entre {} y {col}", p.value),
        ),
        format!("La intensidad de la asociación es {} (V de Cramér = {}).", size_word(v, [0.1, 0.3, 0.5]), num(v, 2)),
    ];
    if let Some((i, j)) = strongest(&c.residuals) {
        out.interpretation.push(format!(
            "La celda que más se aparta de la independencia es «{}» × «{}» (residuo ajustado {}).",
            tab.rows[i],
            tab.cols[j],
            num(c.residuals[i][j], 1)
        ));
    }
    contingency_visuals(&mut out, &tab, &c, &p.value, col);
    out.payload = json!({ "resolved_test": p.test });
    Ok(out)
}

fn strongest(r: &[Vec<f64>]) -> Option<(usize, usize)> {
    (0..r.len())
        .flat_map(|i| (0..r[i].len()).map(move |j| (i, j)))
        .filter(|(i, j)| r[*i][*j].abs() > 1.96)
        .max_by(|a, b| r[a.0][a.1].abs().total_cmp(&r[b.0][b.1].abs()))
}

fn contingency_visuals(out: &mut AnalysisResult, tab: &CrossTab, c: &crate::contingency::ChiSquare, row: &str, col: &str) {
    let grid = |id: &str, title: &str, values: &[Vec<f64>], f: Nf, section: Section| {
        let mut cols = vec![(row, Nf::Auto)];
        cols.extend(tab.cols.iter().map(|c| (c.as_str(), f)));
        let mut t = ResultTable::new(id, title, &cols).section(section);
        for (name, r) in tab.rows.iter().zip(values) {
            let mut cells = vec![Cell::from(name.as_str())];
            cells.extend(r.iter().map(|v| Cell::from(*v)));
            t.push(cells);
        }
        t
    };
    out.tables.push(grid("observed", "Frecuencias observadas", &tab.counts, Nf::Integer, Section::Summary));
    out.tables.push(grid("expected", "Frecuencias esperadas", &c.expected, Nf::Money, Section::Summary));
    out.tables.push(grid("residuals", "Residuos estandarizados ajustados", &c.residuals, Nf::Money, Section::Diagnostics));
    out.charts.push(
        Chart::new(
            "bars",
            "Composición por categoría",
            ChartData::Bar {
                categories: tab.rows.clone(),
                series: tab
                    .cols
                    .iter()
                    .enumerate()
                    .map(|(j, name)| BarSeries {
                        name: name.clone(),
                        values: tab.counts.iter().map(|r| r[j] / r.iter().sum::<f64>() * 100.0).collect(),
                    })
                    .collect(),
                horizontal: false,
                stacked: true,
                markers: vec![],
                lines: vec![],
            },
        )
        .labels(row, "% de la fila"),
    );
    let m = c.residuals.iter().flatten().fold(2.0f64, |m, v| m.max(v.abs()));
    out.charts.push(
        Chart::new(
            "residual_map",
            "Mapa de residuos ajustados",
            ChartData::Heatmap { x: tab.cols.clone(), y: tab.rows.clone(), values: c.residuals.clone(), min: -m, max: m },
        )
        .labels(col, row),
    );
}

// ---------------------------------------------------------------- correlation

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct CorrelationParams {
    /// Columnas numéricas (al menos dos).
    pub columns: Vec<String>,
    #[serde(default)]
    pub method: CorrelationMethod,
}

pub fn correlation(t: &Table, p: &CorrelationParams) -> Result<AnalysisResult> {
    let k = p.columns.len();
    if !(2..=40).contains(&k) {
        return Err(StatError::invalid("Selecciona entre 2 y 40 columnas numéricas."));
    }
    let cols: Vec<&[f64]> = p.columns.iter().map(|c| t.numeric(c)).collect::<Result<_>>()?;
    let mut r = vec![vec![1.0; k]; k];
    let mut pv = vec![vec![0.0; k]; k];
    let mut pairs = Vec::new();
    for i in 0..k {
        for j in i + 1..k {
            let (x, y): (Vec<f64>, Vec<f64>) = cols[i]
                .iter()
                .zip(cols[j])
                .filter(|(a, b)| a.is_finite() && b.is_finite())
                .map(|(a, b)| (*a, *b))
                .unzip();
            let (c, prob) = correlate(&x, &y, p.method)?;
            r[i][j] = c;
            r[j][i] = c;
            pv[i][j] = prob;
            pv[j][i] = prob;
            pairs.push((i, j, c, prob, x.len()));
        }
    }
    let mut out = AnalysisResult::new(Module::Stats, format!("Correlación de {}", p.method.label()));
    out.subtitle = p.columns.join(", ");
    pairs.sort_by(|a, b| b.2.abs().total_cmp(&a.2.abs()));
    let mut table = ResultTable::new(
        "pairs",
        "Pares ordenados por intensidad",
        &[("Variable A", Nf::Auto), ("Variable B", Nf::Auto), ("Coeficiente", Nf::Auto), ("Valor p", Nf::PValue), ("n", Nf::Integer)],
    );
    for (i, j, c, prob, n) in &pairs {
        table.push(vec![p.columns[*i].as_str().into(), p.columns[*j].as_str().into(), (*c).into(), (*prob).into(), (*n).into()]);
    }
    let matrix = |id: &str, title: &str, m: &[Vec<f64>], f: Nf| {
        let mut cols = vec![("", Nf::Auto)];
        cols.extend(p.columns.iter().map(|c| (c.as_str(), f)));
        let mut t = ResultTable::new(id, title, &cols);
        for (name, row) in p.columns.iter().zip(m) {
            let mut cells = vec![Cell::from(name.as_str())];
            cells.extend(row.iter().map(|v| Cell::from(*v)));
            t.push(cells);
        }
        t
    };
    out.tables = vec![table, matrix("matrix", "Matriz de coeficientes", &r, Nf::Auto), matrix("p_matrix", "Matriz de valores p", &pv, Nf::PValue)];
    let significant = pairs.iter().filter(|x| x.3 < 0.05).count();
    if let Some((i, j, c, prob, n)) = pairs.first().copied() {
        out.metrics = vec![
            Metric::new("strongest", "Correlación más intensa", c),
            Metric::new("strongest_pair", "Par", format!("{} – {}", p.columns[i], p.columns[j])),
            Metric::new("p_value", "Valor p", prob).format(Nf::PValue),
            Metric::new("significant", "Pares con p < 0,05", significant).format(Nf::Integer),
            Metric::new("n", "Observaciones del par", n).format(Nf::Integer),
        ];
        if c.is_finite() {
            out.interpretation.push(format!(
                "La relación más intensa es {} – {}: {} y {} ({} = {}, {}).",
                p.columns[i],
                p.columns[j],
                if c > 0.0 { "positiva" } else { "negativa" },
                if c.abs() > 0.7 { "fuerte" } else if c.abs() > 0.4 { "moderada" } else { "débil" },
                p.method.label(),
                num(c, 3),
                p_value(prob)
            ));
        }
        if pairs.len() > 1 {
            out.interpretation.push(format!(
                "{significant} de {} pares tienen p < 0,05. Con varios contrastes simultáneos cabe esperar algún falso positivo.",
                pairs.len()
            ));
        }
        out.interpretation.push("La correlación no implica causalidad.".into());
    }
    out.charts.push(Chart::new(
        "heatmap",
        "Matriz de correlaciones",
        ChartData::Heatmap { x: p.columns.clone(), y: p.columns.clone(), values: r, min: -1.0, max: 1.0 },
    ));
    if let Some((i, j, ..)) = pairs.first() {
        out.charts.push(scatter_chart(t, &p.columns[*i], &p.columns[*j])?);
    }
    Ok(out)
}

/// Scatter plot of two columns with the OLS line and its 95% confidence band.
pub fn scatter_chart(t: &Table, x_name: &str, y_name: &str) -> Result<Chart> {
    let c = t.complete_numeric(&[x_name.into(), y_name.into()])?;
    let (x, y) = (&c[0], &c[1]);
    let n = x.len();
    if n < 3 {
        return Err(StatError::insufficient("la dispersión", 3, n));
    }
    let r = pearson(x, y);
    let mut lines = vec![];
    let mut bands = vec![];
    if r.is_finite() {
        let (mx, my) = (mean(x), mean(y));
        let sxx: f64 = x.iter().map(|v| (v - mx).powi(2)).sum();
        let slope = x.iter().zip(y).map(|(a, b)| (a - mx) * (b - my)).sum::<f64>() / sxx;
        let sse: f64 = x.iter().zip(y).map(|(a, b)| (b - my - slope * (a - mx)).powi(2)).sum();
        let s = (sse / (n as f64 - 2.0)).sqrt();
        let tq = t_quantile(0.975, n as f64 - 2.0);
        let (lo, hi) = x.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| (a.min(*v), b.max(*v)));
        let gx: Vec<f64> = (0..=60).map(|i| lo + (hi - lo) * f64::from(i) / 60.0).collect();
        let fit: Vec<f64> = gx.iter().map(|v| my + slope * (v - mx)).collect();
        let half: Vec<f64> = gx.iter().map(|v| tq * s * (1.0 / n as f64 + (v - mx).powi(2) / sxx).sqrt()).collect();
        lines.push(LineSeries::new(&format!("OLS: y = {} + {}·x", auto(my - slope * mx), auto(slope)), &gx, &fit));
        bands.push(Band::new(
            "IC 95%",
            &gx,
            &fit.iter().zip(&half).map(|(f, h)| f - h).collect::<Vec<_>>(),
            &fit.iter().zip(&half).map(|(f, h)| f + h).collect::<Vec<_>>(),
        ));
    }
    Ok(Chart::new(
        "scatter",
        format!("{y_name} frente a {x_name}"),
        ChartData::Scatter { points: vec![PointSet::new("Observaciones", x, y)], lines, bands, markers: vec![], vectors: vec![] },
    )
    .labels(x_name, y_name))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dist::norm_quantile;
    use stataxis_core::Column;

    fn table() -> Table {
        let n = 60;
        let z = |i: usize, k: usize| norm_quantile(((i * k % n) as f64 + 0.5) / n as f64);
        let g: Vec<Option<&str>> = (0..n).map(|i| Some(if i % 2 == 0 { "control" } else { "tratamiento" })).collect();
        let y: Vec<f64> = (0..n).map(|i| 10.0 + z(i, 7) + if i % 2 == 0 { 0.0 } else { 3.0 }).collect();
        Table::new(vec![
            Column::text("grupo", &g),
            Column::numeric("skew", (0..n).map(|i| (1.8 * z(i, 11)).exp()).collect()),
            Column::numeric("antes", y.iter().enumerate().map(|(i, v)| v - 0.5 - 0.1 * z(i, 13)).collect()),
            Column::numeric("y", y),
        ])
    }

    fn params(test: TestKind, value: &str) -> HypothesisParams {
        HypothesisParams { test, value: value.into(), group: Some("grupo".into()), second: None, levels: vec![], alpha: 0.05, correction: Correction::Holm }
    }

    #[test]
    fn violated_assumption_offers_a_runnable_alternative() {
        let t = table();
        let p = params(TestKind::TStudent, "skew");
        let r = hypothesis_test(&t, &p).unwrap();
        let action = r.assumptions.iter().find_map(|a| a.action.clone()).expect("quick action");
        let mut merged = serde_json::to_value(&p).unwrap();
        for (k, v) in action.params.as_object().unwrap() {
            merged[k] = v.clone();
        }
        let again = hypothesis_test(&t, &serde_json::from_value(merged).unwrap()).unwrap();
        assert_eq!(again.title, "Mann-Whitney U");
    }

    #[test]
    fn auto_selects_by_assumptions() {
        let t = table();
        assert_eq!(hypothesis_test(&t, &params(TestKind::Auto, "y")).unwrap().title, "t de Student");
        assert_eq!(hypothesis_test(&t, &params(TestKind::Auto, "skew")).unwrap().title, "Mann-Whitney U");
        let mut p = params(TestKind::Auto, "y");
        p.second = Some("antes".into());
        assert_eq!(hypothesis_test(&t, &p).unwrap().title, "t pareado");
    }

    #[test]
    fn every_analysis_produces_output() {
        let t = table();
        let d = describe(&t, &DescribeParams { columns: vec!["y".into()], group: Some("grupo".into()) }).unwrap();
        assert_eq!(d.tables[0].rows.len(), 2);
        assert_eq!(d.metric("n"), Some(60.0));
        assert!(!normality(&t, &NormalityParams { column: "y".into(), group: None, alpha: 0.05 }).unwrap().charts.is_empty());
        assert!(fit_distribution(&t, &FitParams { column: "skew".into(), families: vec![] }).unwrap().metric("aic").is_some());
        let c = correlation(&t, &CorrelationParams { columns: vec!["y".into(), "antes".into(), "skew".into()], method: CorrelationMethod::Pearson }).unwrap();
        assert!(c.metric("strongest").unwrap() > 0.9);
    }

    #[test]
    fn invalid_requests_are_explained() {
        let t = table();
        assert!(matches!(hypothesis_test(&t, &params(TestKind::TStudent, "nope")), Err(StatError::ColumnNotFound(_))));
        assert!(hypothesis_test(&t, &params(TestKind::TPaired, "y")).is_err());
        assert!(describe(&t, &DescribeParams { columns: vec![], group: None }).is_err());
        assert!(correlation(&t, &CorrelationParams { columns: vec!["y".into()], method: CorrelationMethod::Pearson }).is_err());
    }
}
