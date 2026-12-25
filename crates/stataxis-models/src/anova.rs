//! Multifactor ANOVA from the design to the best conditions.

use crate::analysis::{action, check, check_alpha};
use crate::factorial::{against, contains, differences, means, optimum, simplify, Choice, Comparison, Data, Fit, Goal, Optimum, Step, Term};
use std::collections::BTreeMap;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;
use stataxis_core::format::{auto, num, p_value, pct};
use stataxis_core::{
    t, tf, AnalysisResult, AssumptionCheck, Cell, Chart, ChartData, LineSeries, Marker, MeanSeries, Metric, Module, NumberFormat as Nf, PointSet, Result,
    ResultTable, RunContext, Section, StatError, Status, Table,
};
use stataxis_stats::analysis::{differences_chart, probability_paper, Statistic};
use stataxis_stats::descriptive::{box_group, summarize, variance};
use stataxis_stats::dist::t_quantile;
use stataxis_stats::means::levene;
use stataxis_stats::normality::recommended;
use stataxis_stats::outliers::identify;
use stataxis_stats::transform::{box_cox, estimate_with};
use stataxis_stats::variances::{variance_ratio, VarianceRatio};

const KIND: &str = "models.anova";

fn default_order() -> usize {
    2
}
fn default_confidence() -> f64 {
    0.95
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Transform {
    #[default]
    None,
    /// Raíz cuadrada.
    Sqrt,
    /// Raíz cuarta.
    Root4,
    /// Logaritmo natural.
    Log,
    /// Box-Cox, con λ estimado si no se indica.
    BoxCox,
}

impl Transform {
    const ALL: [Self; 5] = [Self::None, Self::Sqrt, Self::Root4, Self::Log, Self::BoxCox];

    fn label(self) -> &'static str {
        match self {
            Self::None => t!("Sin transformar"),
            Self::Sqrt => t!("Raíz cuadrada"),
            Self::Root4 => t!("Raíz cuarta"),
            Self::Log => t!("Logaritmo"),
            Self::BoxCox => "Box-Cox",
        }
    }
}

/// Transformation with everything needed to undo it.
#[derive(Debug, Clone, Copy)]
struct Scale {
    kind: Transform,
    lambda: f64,
}

impl Scale {
    fn forward(self, y: f64) -> f64 {
        match self.kind {
            Transform::None => y,
            Transform::Sqrt => y.sqrt(),
            Transform::Root4 => y.sqrt().sqrt(),
            Transform::Log => y.ln(),
            Transform::BoxCox => box_cox(y, self.lambda),
        }
    }

    fn back(self, z: f64) -> f64 {
        match self.kind {
            Transform::None => z,
            Transform::Sqrt => z.max(0.0).powi(2),
            Transform::Root4 => z.max(0.0).powi(4),
            Transform::Log => z.exp(),
            Transform::BoxCox if self.lambda.abs() < 1e-12 => z.exp(),
            Transform::BoxCox => (self.lambda * z + 1.0).max(0.0).powf(1.0 / self.lambda),
        }
    }

    fn name(self, response: &str) -> String {
        match self.kind {
            Transform::None => response.into(),
            Transform::Sqrt => format!("√{response}"),
            Transform::Root4 => format!("⁴√{response}"),
            Transform::Log => format!("ln({response})"),
            Transform::BoxCox => format!("Box-Cox({response}; λ = {})", num(self.lambda, 3)),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct AnovaParams {
    /// Columna numérica de respuesta.
    pub response: String,
    /// Columnas de los factores.
    pub factors: Vec<String>,
    /// Orden máximo de las interacciones: 1 (solo efectos simples), 2 o 3.
    #[serde(default = "default_order")]
    pub order: usize,
    /// Efectos que se excluyen a mano, como `mano` o `mano:angulo`. Con un efecto salen también las interacciones que lo contienen.
    #[serde(default)]
    pub excluded: Vec<String>,
    /// Quita paso a paso los efectos no significativos.
    #[serde(default)]
    pub simplify: bool,
    #[serde(default)]
    pub transform: Transform,
    /// λ de Box-Cox; vacío para estimarlo.
    #[serde(default)]
    pub lambda: Option<f64>,
    /// Confianza de los intervalos de las medias (0,90, 0,95 o 0,99).
    #[serde(default = "default_confidence")]
    pub confidence: f64,
    #[serde(default)]
    pub comparison: Comparison,
    /// Con Dunnett, nivel de control de cada factor. Sin indicarlo, el primero.
    #[serde(default)]
    pub controls: BTreeMap<String, String>,
    /// Qué se busca en las condiciones óptimas.
    #[serde(default)]
    pub goal: Goal,
    /// Interacciones cuyo gráfico intercambia eje y leyenda.
    #[serde(default)]
    pub swapped: Vec<String>,
    /// Columna que identifica las filas en los avisos, como el orden de ejecución.
    #[serde(default)]
    pub id: Option<String>,
}

struct Study {
    data: Data,
    fit: Fit,
    steps: Vec<Step>,
    scale: Scale,
    /// Response in its own units.
    raw: Vec<f64>,
}

fn starting_terms(d: &Data, p: &AnovaParams) -> Result<Vec<Term>> {
    if !(1..=3).contains(&p.order) {
        return Err(StatError::invalid(t!("El orden de las interacciones debe ser 1, 2 o 3.")));
    }
    let out: Vec<Term> = p.excluded.iter().map(|e| d.find(e)).collect::<Result<_>>()?;
    let terms: Vec<Term> = d.terms(p.order).into_iter().filter(|t| !out.iter().any(|o| contains(t, o))).collect();
    if terms.is_empty() {
        return Err(StatError::invalid(t!("Se han excluido todos los efectos del modelo.")));
    }
    Ok(terms)
}

fn scale_of(d: &Data, terms: &[Term], kind: Transform, lambda: Option<f64>) -> Result<Scale> {
    let least = d.y.iter().copied().fold(f64::INFINITY, f64::min);
    if least < 0.0 && kind != Transform::None {
        return Err(StatError::invalid(t!("La respuesta tiene valores negativos y no admite esta transformación.")));
    }
    if least == 0.0 && matches!(kind, Transform::Log | Transform::BoxCox) {
        return Err(StatError::invalid(t!("La respuesta tiene ceros y no admite logaritmo ni Box-Cox.")));
    }
    let lambda = match (kind, lambda) {
        (Transform::BoxCox, None) => {
            // The likelihood of the model, not that of the raw response.
            estimate_with(&d.y, |z| Fit::new(&d.with_response(z.to_vec()), terms).map_or(f64::NAN, |f| f.sse / z.len() as f64))?.lambda
        }
        (_, l) => l.unwrap_or(1.0),
    };
    Ok(Scale { kind, lambda })
}

fn study_data(data: Data, p: &AnovaParams) -> Result<Study> {
    let terms = starting_terms(&data, p)?;
    let scale = scale_of(&data, &terms, p.transform, p.lambda)?;
    let raw = data.y.clone();
    let data = data.with_response(raw.iter().map(|y| scale.forward(*y)).collect());
    let (fit, steps) = if p.simplify { simplify(&data, terms)? } else { (Fit::new(&data, &terms)?, vec![]) };
    Ok(Study { data, fit, steps, scale, raw })
}

fn study(table: &Table, p: &AnovaParams) -> Result<Study> {
    if !(0.5..=0.999).contains(&p.confidence) {
        return Err(StatError::invalid(t!("El nivel de confianza debe estar entre 50 % y 99,9 %.")));
    }
    study_data(Data::read(table, &p.response, &p.factors)?, p)
}

/// Residuals and fitted values for the columns saved in the table.
pub fn fitted(table: &Table, p: &AnovaParams) -> Result<(Vec<usize>, Vec<Vec<f64>>)> {
    let s = study(table, p)?;
    let cook = s.fit.cook();
    // Predictions go in the units of the response.
    let predicted = s.fit.fitted.iter().map(|z| s.scale.back(*z)).collect();
    Ok((s.data.rows, vec![s.fit.residuals, predicted, s.fit.studentized, s.fit.leverage, cook]))
}

fn tone(p: f64) -> Status {
    if p < 0.05 {
        Status::Violated
    } else {
        Status::Ok
    }
}

/// Numbers that the comparison of models needs, in the units of the response.
pub fn fit_summary(title: &str, model: &str, kind: &str, response: &str, observed: &[f64], predicted: &[f64], parameters: usize) -> serde_json::Value {
    let n = observed.len();
    let m = stataxis_stats::descriptive::mean(observed);
    let sse: f64 = observed.iter().zip(predicted).map(|(y, f)| (y - f).powi(2)).sum();
    let sst: f64 = observed.iter().map(|y| (y - m).powi(2)).sum();
    let df = n.saturating_sub(parameters);
    json!({ "title": title, "model": model, "kind": kind, "response": response, "n": n, "parameters": parameters, "sse": sse, "sst": sst, "df": df, "sigma": (sse / df as f64).sqrt(), "aic": crate::factorial::aic(sse, n, parameters) })
}

pub fn anova(table: &Table, p: &AnovaParams, ctx: &RunContext) -> Result<AnalysisResult> {
    let s = study(table, p)?;
    ctx.check()?;
    let (d, f) = (&s.data, &s.fit);
    if p.comparison == Comparison::Dunnett {
        for f in &d.factors {
            if let Some(c) = p.controls.get(&f.name).filter(|c| !f.levels.contains(c)) {
                return Err(StatError::invalid(tf!("El nivel de control «{}» no está en los datos de «{}» que se analizan.", c, f.name)));
            }
        }
    }
    let shown = s.scale.name(&p.response);
    let mut out = AnalysisResult::new(Module::Models, tf!("ANOVA multifactorial · {}", shown));
    let model = f.terms.iter().map(|t| d.name(t)).collect::<Vec<_>>().join(" + ");
    out.subtitle = model.clone();
    let significant = f.effects.iter().filter(|e| e.p < 0.05).count();
    out.metrics = vec![
        Metric::new("r2", "R²", f.r_squared()),
        Metric::new("adj_r2", t!("R² ajustado"), f.adjusted()),
        Metric::new("sigma", t!("Desv. típica residual"), f.mse.sqrt()),
        Metric::new("significant", t!("Efectos con p < 0,05"), significant).format(Nf::Integer),
        Metric::new("effects", t!("Efectos en el modelo"), f.terms.len()).format(Nf::Integer),
        Metric::new("df_residual", t!("gl residuales"), f.df).format(Nf::Integer),
        Metric::new("n", t!("Observaciones"), d.n()).format(Nf::Integer),
    ];
    out.tables.push(anova_table("anova", t!("Tabla ANOVA (sumas de cuadrados tipo III)"), d, f));
    out.tables.push(counts(f));
    if !s.steps.is_empty() {
        out.tables.push(steps_table(&s));
    }
    mean_results(&mut out, &s, p, &shown);
    ctx.check()?;
    let anomalies = residual_results(&mut out, table, &s, p, &shown)?;
    let uneven = variance_results(&mut out, &s, &shown);
    let best = optimum(d, f, p.goal, p.comparison.of_means(), p.confidence)?;
    if let Some(o) = &best {
        optimum_results(&mut out, &s, p, o, uneven);
    }
    let mut text = vec![
        tf!("El modelo explica el {} de la variabilidad de {}, con una desviación típica residual de {}.", pct(f.r_squared(), 1), shown, auto(f.mse.sqrt())),
        effects_text(d, f),
    ];
    if p.simplify {
        text.push(if s.steps.is_empty() { t!("La simplificación no ha encontrado efectos que quitar.").into() } else { tf!("La simplificación ha terminado en {} pasos con el modelo {}.", s.steps.len(), model) });
    }
    text.append(&mut out.interpretation);
    out.interpretation = text;
    let predicted: Vec<f64> = f.fitted.iter().map(|z| s.scale.back(*z)).collect();
    out.payload = json!({
        "fit": fit_summary(&out.title, &model, KIND, &p.response, &s.raw, &predicted, f.beta.len()),
        "anomalies": anomalies,
        "terms": f.terms.iter().map(|t| d.name(t)).collect::<Vec<_>>(),
        "optimum": best.map(|o| optimum_json(d, &s, &o)),
    });
    Ok(out)
}

fn anova_table(id: &str, title: &str, d: &Data, f: &Fit) -> ResultTable {
    let mut t = ResultTable::new(
        id,
        title,
        &[(t!("Fuente"), Nf::Auto), (t!("Suma de cuadrados"), Nf::Auto), (t!("gl"), Nf::Integer), (t!("Cuadrado medio"), Nf::Auto), (t!("Razón-F"), Nf::Auto), (t!("Valor p"), Nf::PValue)],
    );
    for e in &f.effects {
        t.push(vec![d.name(&e.term).into(), e.ss.into(), e.df.into(), e.ms.into(), e.f.into(), e.p.into()]);
    }
    t.push(vec![t!("Residuos").into(), f.sse.into(), f.df.into(), f.mse.into(), Cell::Null, Cell::Null]);
    t.push(vec![t!("Total (corregido)").into(), f.sst.into(), (d.n() - 1).into(), Cell::Null, Cell::Null, Cell::Null]);
    t
}

/// Number of effects in every range of p, by order.
fn counts(f: &Fit) -> ResultTable {
    let mut t = ResultTable::new(
        "p_ranges",
        t!("Recuento de efectos según su valor p"),
        &[(t!("Tramo"), Nf::Auto), (t!("Efectos simples"), Nf::Integer), (t!("Interacciones dobles"), Nf::Integer), (t!("Interacciones triples"), Nf::Integer), (t!("Total"), Nf::Integer)],
    );
    let ranges: [(&str, f64, f64); 4] = [(t!("p < 0,01"), 0.0, 0.01), (t!("0,01 ≤ p < 0,05"), 0.01, 0.05), (t!("0,05 ≤ p < 0,10"), 0.05, 0.10), (t!("Total con p < 0,10"), 0.0, 0.10)];
    for (label, lo, hi) in ranges {
        let of = |order: usize| f.effects.iter().filter(|e| (order == 0 || e.term.len() == order) && e.p >= lo && e.p < hi).count();
        t.push(vec![label.into(), of(1).into(), of(2).into(), of(3).into(), of(0).into()]);
    }
    t
}

fn steps_table(s: &Study) -> ResultTable {
    let mut t = ResultTable::new(
        "steps",
        t!("Pasos de la simplificación"),
        &[(t!("Paso"), Nf::Integer), (t!("Motivo"), Nf::Auto), (t!("Efectos que salen"), Nf::Auto), (t!("Efectos que quedan"), Nf::Integer), (t!("gl residuales"), Nf::Integer), (t!("Desv. típica residual"), Nf::Auto), ("R²", Nf::Auto)],
    );
    for (i, step) in s.steps.iter().enumerate() {
        let removed = step.removed.iter().map(|t| s.data.name(t)).collect::<Vec<_>>().join(", ");
        t.push(vec![(i + 1).into(), step.reason.into(), removed.into(), step.kept.into(), step.df.into(), step.mse.sqrt().into(), step.r_squared.into()]);
    }
    t
}

fn effects_text(d: &Data, f: &Fit) -> String {
    let list = |interactions: bool| {
        let mut e: Vec<_> = f.effects.iter().filter(|e| e.p < 0.05 && (e.term.len() > 1) == interactions).collect();
        e.sort_by(|a, b| b.f.total_cmp(&a.f));
        e.iter().map(|e| format!("{} ({})", d.name(&e.term), p_value(e.p))).collect::<Vec<_>>().join(", ")
    };
    match (list(false), list(true)) {
        (a, b) if a.is_empty() && b.is_empty() => t!("Ningún efecto es significativo al 5 %.").into(),
        (a, b) if b.is_empty() => tf!("Efectos significativos al 5 %, de mayor a menor F: {}. Ninguna interacción lo es.", a),
        (a, b) if a.is_empty() => tf!("Interacciones significativas al 5 %: {}. El efecto de esos factores depende del nivel del otro.", b),
        (a, b) => tf!("Efectos significativos al 5 %, de mayor a menor F: {}. Interacciones significativas: {}; en ellas el efecto de un factor depende del nivel del otro.", a, b),
    }
}

/// Means by least squares of every effect in the model, with their charts.
fn mean_results(out: &mut AnalysisResult, s: &Study, p: &AnovaParams, shown: &str) {
    let (d, f) = (&s.data, &s.fit);
    let level = pct(p.confidence, 0);
    let method = p.comparison.of_means().label();
    let dunnett = p.comparison == Comparison::Dunnett;
    let transformed = s.scale.kind != Transform::None;
    let mut heads = vec![
        (t!("Efecto"), Nf::Auto),
        (t!("Nivel"), Nf::Auto),
        ("n", Nf::Integer),
        (t!("Media MC"), Nf::Auto),
        (t!("Error est."), Nf::Auto),
        (t!("Límite inferior"), Nf::Auto),
        (t!("Límite superior"), Nf::Auto),
    ];
    if transformed {
        heads.push((t!("Media en unidades originales"), Nf::Auto));
    }
    let mut table = ResultTable::new("means", &tf!("Medias por mínimos cuadrados con intervalos {} al {}", method, level), &heads);
    let mut pairs = ResultTable::new(
        "comparisons",
        &if dunnett { tf!("Comparación de cada media con el control (Dunnett al {})", level) } else { tf!("Comparación de medias por parejas ({} al {})", method, level) },
        &[(t!("Efecto"), Nf::Auto), (t!("Pareja"), Nf::Auto), (t!("Diferencia"), Nf::Auto), (t!("Límite ±"), Nf::Auto), (t!("p ajustado"), Nf::PValue), (t!("Significativa"), Nf::Auto)],
    );
    if !dunnett {
        pairs.columns.remove(4);
    }
    // Level of control of each factor.
    let control: Vec<usize> = d.factors.iter().map(|f| p.controls.get(&f.name).and_then(|c| f.levels.iter().position(|l| l == c)).unwrap_or(0)).collect();
    let chart = |data: ChartData, name: &str, x: &str| Chart::new(&format!("means:{name}"), tf!("Medias e intervalos {} al {} · {}", method, level, name), data).labels(x, shown);
    let (mut charts, mut against_charts) = (Vec::new(), Vec::new());
    for term in &f.terms {
        let cells = means(d, f, term, p.comparison.of_means(), p.confidence);
        let name = d.name(term);
        let label = |levels: &[usize]| term.iter().zip(levels).map(|(f, l)| d.factors[*f].levels[*l].as_str()).collect::<Vec<_>>().join(" · ");
        for c in cells.iter().take(200) {
            let mut row: Vec<Cell> = vec![name.as_str().into(), label(&c.levels).into(), c.n.into(), c.mean.into(), c.se.into(), c.low.into(), c.high.into()];
            if transformed {
                row.push(s.scale.back(c.mean).into());
            }
            table.push(row);
        }
        if dunnett && (2..=30).contains(&cells.len()) {
            let own: Vec<usize> = term.iter().map(|f| control[*f]).collect();
            let list = against(f, &cells, cells.iter().position(|c| c.levels == own).unwrap_or(0), p.confidence);
            for (x, pv) in &list {
                pairs.push(vec![name.as_str().into(), format!("{} - {}", label(&cells[x.a].levels), label(&cells[x.b].levels)).into(), x.difference.into(), x.margin.into(), (*pv).into(), Cell::Bool(x.difference.abs() > x.margin)]);
            }
            if let [only] = term[..] {
                let rows: Vec<(String, [f64; 3])> = list.iter().map(|(x, _)| (label(&cells[x.a].levels), [x.difference, x.difference - x.margin, x.difference + x.margin])).collect();
                let base = &d.factors[only].levels[control[only]];
                if !rows.is_empty() {
                    against_charts.push(differences_chart(&format!("control:{name}"), &tf!("{}: diferencias con el control «{}»", name, base), &tf!("Diferencia en {}", shown), &tf!("IC {}", level), &rows));
                }
            }
        } else if !dunnett && cells.len() <= 30 && pairs.rows.len() < 600 {
            for x in differences(f, &cells, p.comparison, p.confidence) {
                pairs.push(vec![name.as_str().into(), format!("{} - {}", label(&cells[x.a].levels), label(&cells[x.b].levels)).into(), x.difference.into(), x.margin.into(), Cell::Bool(x.difference.abs() > x.margin)]);
            }
        }
        if charts.len() >= 16 {
            continue;
        }
        let series = |name: String, picked: Vec<&crate::factorial::CellMean>| MeanSeries { name, mean: picked.iter().map(|c| c.mean).collect(), low: picked.iter().map(|c| c.low).collect(), high: picked.iter().map(|c| c.high).collect() };
        if let [only] = term[..] {
            charts.push(chart(ChartData::Means { categories: d.factors[only].levels.clone(), series: vec![series(name.clone(), cells.iter().collect())], legend: String::new() }, &name, &name));
            continue;
        }
        // One factor on the axis and the rest in the legend, or the other way round.
        let swap = p.swapped.iter().any(|w| d.find(w).is_ok_and(|t| t == *term));
        let axis = if swap { term.len() - 1 } else { 0 };
        let rest: Vec<usize> = (0..term.len()).filter(|i| *i != axis).collect();
        let mut groups: Vec<Vec<usize>> = cells.iter().map(|c| rest.iter().map(|i| c.levels[*i]).collect()).collect();
        groups.sort();
        groups.dedup();
        if groups.len() > 12 {
            continue;
        }
        let list = groups
            .iter()
            .map(|g| {
                let picked = cells.iter().filter(|c| rest.iter().zip(g).all(|(i, l)| c.levels[*i] == *l)).collect();
                series(rest.iter().zip(g).map(|(i, l)| d.factors[term[*i]].levels[*l].as_str()).collect::<Vec<_>>().join(" · "), picked)
            })
            .collect();
        let legend = rest.iter().map(|i| d.factors[term[*i]].name.as_str()).collect::<Vec<_>>().join(" · ");
        let x = &d.factors[term[axis]];
        charts.push(chart(ChartData::Means { categories: x.levels.clone(), series: list, legend }, &name, &x.name));
    }
    // Interactions first: they change how simple effects are read.
    charts.sort_by_key(|c| usize::from(!c.id.contains(':') || !c.id["means:".len()..].contains(':')));
    out.charts.extend(charts);
    out.charts.extend(against_charts);
    out.tables.push(table);
    out.tables.push(pairs);
}

fn scatter(points: Vec<PointSet>, markers: Vec<Marker>) -> ChartData {
    ChartData::Scatter { points, lines: vec![], bands: vec![], markers, vectors: vec![] }
}

fn residual_results(out: &mut AnalysisResult, table: &Table, s: &Study, p: &AnovaParams, shown: &str) -> Result<serde_json::Value> {
    let (d, f) = (&s.data, &s.fit);
    let names = identify(table, p.id.as_ref(), &d.rows)?;
    let labels: Vec<String> = names.iter().map(|n| n.0.clone()).collect();
    let sum = summarize(&f.residuals);
    let mut summary = ResultTable::new("residual_summary", t!("Resumen de los residuos"), &[(t!("Estadístico"), Nf::Auto), (t!("Valor"), Nf::Auto)]).section(Section::Diagnostics);
    for stat in [Statistic::Count, Statistic::Mean, Statistic::Variance, Statistic::Std, Statistic::Min, Statistic::Max, Statistic::Range, Statistic::StdSkewness, Statistic::StdKurtosis] {
        // The mean is zero up to rounding.
        let v = stat.of(&sum, &f.residuals);
        summary.push(vec![stat.label().into(), if v.abs() < 1e-12 { 0.0 } else { v }.into()]);
    }
    let mut check_normal = check("normality", t!("Normalidad de los residuos"), Status::Warn, t!("No se pudo evaluar la normalidad de los residuos."));
    if let Ok((test, r)) = recommended(&f.residuals) {
        summary.push(vec![test.into(), r.statistic.into()]);
        summary.push(vec![tf!("Valor p ({})", test).into(), r.p_value.into()]);
        out.metrics.push(Metric::new("residual_normality", &tf!("p {} residuos", test), r.p_value).format(Nf::PValue).tone(tone(r.p_value)));
        check_normal = AssumptionCheck {
            statistic: Some(r.statistic),
            p_value: Some(r.p_value),
            action: if r.p_value < 0.05 && p.transform == Transform::None { action(t!("Probar transformaciones"), "models.transformations", json!({})) } else { None },
            ..check(
                "normality",
                t!("Normalidad de los residuos"),
                if r.p_value < 0.05 { Status::Violated } else { Status::Ok },
                if r.p_value < 0.05 {
                    tf!("{} rechaza la normalidad de los residuos ({}). Revisa las observaciones anómalas o prueba una transformación.", test, p_value(r.p_value))
                } else {
                    tf!("{} no detecta desviaciones de la normalidad en los residuos ({}).", test, p_value(r.p_value))
                },
            )
        };
    }
    out.tables.push(summary);
    let (paper, beyond) = probability_paper("residual_paper", t!("Papel probabilístico normal de los residuos"), t!("Residuo"), &f.residuals.iter().copied().zip(labels.iter().cloned()).collect::<Vec<_>>());
    out.charts.push(paper.section(Section::Diagnostics));
    let deleted = f.deleted();
    let mut order: Vec<usize> = (0..d.n()).filter(|i| deleted[*i].abs() > 2.0).collect();
    order.sort_by(|a, b| deleted[*b].abs().total_cmp(&deleted[*a].abs()));
    order.truncate(30);
    let mut unusual = ResultTable::new(
        "anomalies",
        t!("Observaciones anómalas"),
        &[(t!("Observación"), Nf::Auto), (shown, Nf::Auto), (t!("Predicho"), Nf::Auto), (t!("Residuo"), Nf::Auto), (t!("Residuo estudentizado"), Nf::Auto), (t!("Fuera de la banda normal"), Nf::Auto), (t!("Valoración"), Nf::Auto)],
    )
    .section(Section::Diagnostics);
    let mut list = Vec::new();
    for i in &order {
        let severe = deleted[*i].abs() > 3.0;
        unusual.push(vec![labels[*i].as_str().into(), d.y[*i].into(), f.fitted[*i].into(), f.residuals[*i].into(), deleted[*i].into(), Cell::Bool(beyond.contains(i)), if severe { t!("Anómala (más de 3 desviaciones)") } else { t!("A revisar (entre 2 y 3)") }.into()]);
        list.push(json!({ "label": names[*i].0, "filter": names[*i].1, "studentized": deleted[*i], "severe": severe }));
    }
    if !unusual.rows.is_empty() {
        out.tables.push(unusual);
    }
    let severe: Vec<usize> = order.iter().copied().filter(|i| deleted[*i].abs() > 3.0).collect();
    out.assumptions.push(check_normal);
    out.assumptions.push(if severe.is_empty() {
        check("anomalies", t!("Observaciones anómalas"), Status::Ok, t!("Ningún residuo estudentizado pasa de 3 en valor absoluto."))
    } else {
        let who = severe.iter().map(|i| labels[*i].as_str()).collect::<Vec<_>>().join(", ");
        let mut c = check("anomalies", t!("Observaciones anómalas"), Status::Warn, tf!("Residuo estudentizado mayor que 3 en {}. Antes de excluir una observación, busca la causa: puede ser un error de medida o de anotación.", who));
        c.action = action(if severe.len() == 1 { t!("Excluirla y recalcular") } else { t!("Excluirlas y recalcular") }, KIND, json!({}));
        if let Some(a) = &mut c.action {
            a.filter = Some(severe.iter().map(|i| names[*i].1.as_str()).collect::<Vec<_>>().join(" & "));
        }
        c
    });
    let set = |x: &[f64]| vec![PointSet::new(t!("Residuos"), x, &f.residuals).labelled(labels.clone())];
    let zero = || vec![Marker::y(0.0, "")];
    out.charts.push(Chart::new("resid_fitted", t!("Residuos frente a predichos"), scatter(set(&f.fitted), zero())).labels(t!("Predicho"), t!("Residuo")).section(Section::Diagnostics));
    // In the order of the identifier when it is a number, otherwise in that of the table.
    let sequence = p.id.as_ref().and_then(|i| table.numeric(i).ok()).map(|v| d.rows.iter().map(|r| v[*r]).collect::<Vec<_>>());
    let label = if sequence.is_some() { p.id.clone().unwrap_or_default() } else { t!("Fila").to_string() };
    let x = sequence.unwrap_or_else(|| d.rows.iter().map(|r| table.row_number(*r) as f64).collect());
    out.charts.push(Chart::new("resid_order", t!("Residuos según el orden"), scatter(set(&x), zero())).labels(&label, t!("Residuo")).section(Section::Diagnostics));
    out.charts.push(
        Chart::new(
            "observed_fitted",
            t!("Observado frente a predicho"),
            ChartData::Scatter {
                points: vec![PointSet::new(t!("Observaciones"), &f.fitted, &d.y).labelled(labels)],
                lines: {
                    let ends = [f.fitted.iter().copied().fold(f64::INFINITY, f64::min), f.fitted.iter().copied().fold(f64::NEG_INFINITY, f64::max)];
                    vec![LineSeries::new(t!("Predicción perfecta"), &ends, &ends).dashed()]
                },
                bands: vec![],
                markers: vec![],
                vectors: vec![],
            },
        )
        .labels(t!("Predicho"), shown)
        .section(Section::Diagnostics),
    );
    Ok(list.into())
}

/// Residual variance by level of each factor. Returns whether some factor has
/// clearly unequal variances.
fn variance_results(out: &mut AnalysisResult, s: &Study, shown: &str) -> bool {
    let (d, f) = (&s.data, &s.fit);
    let mut by_level = ResultTable::new("level_variances", t!("Varianza de los residuos por nivel"), &[(t!("Factor"), Nf::Auto), (t!("Nivel"), Nf::Auto), ("n", Nf::Integer), (t!("Varianza"), Nf::Auto), (t!("Desviación típica"), Nf::Auto)]).section(Section::Validation);
    let mut ratios = ResultTable::new(
        "variance_ratios",
        t!("Comparación de varianzas entre niveles"),
        &[
            (t!("Factor"), Nf::Auto),
            (t!("Mayor varianza"), Nf::Auto),
            (t!("Menor varianza"), Nf::Auto),
            (t!("Razón s²máx/s²mín"), Nf::Auto),
            (t!("p método de clase: P(F(n1-1; n2-1) > razón)"), Nf::PValue),
            (t!("p de Hartley exacto (k niveles)"), Nf::PValue),
            (t!("p de Levene (mediana)"), Nf::PValue),
        ],
    )
    .section(Section::Validation);
    let mut worst: Option<(String, VarianceRatio, f64)> = None;
    for k in 0..d.factors.len() {
        let name = &d.factors[k].name;
        let groups = d.split(k, &f.residuals);
        let vars: Vec<(f64, f64)> = groups.iter().map(|g| (variance(&g.1), g.1.len() as f64 - 1.0)).collect();
        for (g, v) in groups.iter().zip(&vars) {
            by_level.push(vec![name.as_str().into(), g.0.as_str().into(), g.1.len().into(), v.0.into(), v.0.sqrt().into()]);
        }
        let lev = levene(&groups, true).map_or(f64::NAN, |l| l.1);
        if let Some(r) = variance_ratio(&vars) {
            ratios.push(vec![name.as_str().into(), groups[r.largest].0.as_str().into(), groups[r.smallest].0.as_str().into(), r.ratio.into(), r.p_simple.into(), r.p_hartley.into(), lev.into()]);
            if worst.as_ref().is_none_or(|w| r.p_hartley < w.1.p_hartley) {
                worst = Some((name.clone(), r, lev));
            }
        }
        if groups.len() <= 20 && k < 8 {
            out.charts.push(
                Chart::new(&format!("resid_box:{name}"), tf!("Residuos por nivel de {}", name), ChartData::Box { groups: groups.iter().map(|(l, v)| box_group(l, v)).collect() })
                    .labels(name, t!("Residuo"))
                    .section(Section::Validation),
            );
        }
    }
    out.tables.push(ratios);
    out.tables.push(by_level);
    // Same effects on the squared residuals, always with every simple effect.
    let mut terms = d.terms(1);
    terms.extend(f.terms.iter().filter(|t| t.len() > 1).cloned());
    let squared = d.with_response(f.residuals.iter().map(|e| e * e).collect());
    let mut spread_effects = Vec::new();
    if let Ok(q) = Fit::new(&squared, &terms) {
        spread_effects = q.effects.iter().filter(|e| e.p < 0.05).map(|e| d.name(&e.term)).collect();
        out.tables.push(anova_table("squared_residuals", t!("ANOVA de los residuos al cuadrado"), &squared, &q).section(Section::Validation));
    }
    let Some((name, r, lev)) = worst else { return false };
    let uneven = r.p_hartley < 0.05 || lev < 0.05 || !spread_effects.is_empty();
    let detail = tf!("La mayor diferencia está en {}: razón de varianzas {} (Hartley, {}; Levene, {}).", name, num(r.ratio, 2), p_value(r.p_hartley), p_value(lev));
    let mut c = check("homoscedasticity", t!("Homocedasticidad"), if uneven { Status::Warn } else { Status::Ok }, if uneven {
        let extra = if spread_effects.is_empty() { String::new() } else { tf!(" Influyen en la dispersión: {}.", spread_effects.join(", ")) };
        format!("{}{} {}", detail, extra, tf!("La dispersión de {} no es la misma en todas las condiciones.", shown))
    } else {
        format!("{detail} {}", t!("No hay indicios de varianzas distintas."))
    });
    c.statistic = Some(r.ratio);
    c.p_value = Some(r.p_hartley);
    out.assumptions.push(c);
    uneven
}

fn level_names(d: &Data, c: &Choice) -> String {
    let f = &d.factors[c.factor];
    if c.levels.len() == f.levels.len() { t!("cualquiera").into() } else { c.levels.iter().map(|l| f.levels[*l].as_str()).collect::<Vec<_>>().join(t!(" o ")) }
}

struct Interval {
    low: f64,
    high: f64,
    inside: f64,
}

/// `predicted ± half` in the units of the response, with the share of runs inside.
fn around(s: &Study, o: &Optimum, half: f64) -> Interval {
    let (a, b) = (o.predicted - half, o.predicted + half);
    let inside = o.runs.iter().filter(|i| s.data.y[**i] >= a && s.data.y[**i] <= b).count() as f64 / o.runs.len() as f64;
    let (x, y) = (s.scale.back(a), s.scale.back(b));
    Interval { low: x.min(y), high: x.max(y), inside }
}

fn exact_half(s: &Study, o: &Optimum) -> f64 {
    t_quantile(0.975, s.fit.df) * (s.fit.mse * (1.0 + o.leverage)).sqrt()
}

fn optimum_json(d: &Data, s: &Study, o: &Optimum) -> serde_json::Value {
    let simple = around(s, o, 1.96 * s.fit.mse.sqrt());
    json!({
        "levels": o.choices.iter().map(|c| json!({ "factor": d.factors[c.factor].name, "levels": c.levels.iter().map(|l| &d.factors[c.factor].levels[*l]).collect::<Vec<_>>() })).collect::<Vec<_>>(),
        "runs": o.runs.len(), "predicted": s.scale.back(o.predicted), "low": simple.low, "high": simple.high,
    })
}

fn optimum_results(out: &mut AnalysisResult, s: &Study, p: &AnovaParams, o: &Optimum, uneven: bool) {
    let d = &s.data;
    let mut table = ResultTable::new("optimum", if p.goal == Goal::Min { t!("Condiciones óptimas (mínimo)") } else { t!("Condiciones óptimas (máximo)") }, &[(t!("Factor"), Nf::Auto), (t!("Niveles"), Nf::Auto), (t!("Motivo"), Nf::Auto)]);
    for c in &o.choices {
        let f = &d.factors[c.factor];
        let mut why: String = if !c.in_model {
            t!("El factor no está en el modelo.").into()
        } else if c.levels.len() + c.discarded.len() > 1 {
            t!("Los intervalos de estas medias se solapan.").into()
        } else {
            t!("Su intervalo no se solapa con los demás.").into()
        };
        if !c.discarded.is_empty() {
            why.push_str(&tf!(" Descartado por su varianza significativamente mayor: {}.", c.discarded.iter().map(|l| f.levels[*l].as_str()).collect::<Vec<_>>().join(", ")));
        }
        table.push(vec![f.name.as_str().into(), if c.levels.len() == f.levels.len() { tf!("cualquiera ({})", f.levels.join(", ")) } else { level_names(d, c) }.into(), why.into()]);
    }
    let predicted = s.scale.back(o.predicted);
    let mut limits = ResultTable::new(
        "optimum_interval",
        t!("Predicción en las condiciones óptimas"),
        &[(t!("Intervalo"), Nf::Auto), (t!("Corridas"), Nf::Integer), (t!("Predicho medio"), Nf::Auto), (t!("Desviación usada"), Nf::Auto), (t!("Límite inferior"), Nf::Auto), (t!("Límite superior"), Nf::Auto), (t!("Observaciones dentro"), Nf::Percent)],
    );
    let mut add = |label: &str, std: f64, half: f64| {
        let i = around(s, o, half);
        limits.push(vec![label.into(), o.runs.len().into(), predicted.into(), std.into(), i.low.into(), i.high.into(), i.inside.into()]);
        i
    };
    let sigma = s.fit.mse.sqrt();
    let main = add(t!("Predicho ± 1,96·√CM residual"), sigma, 1.96 * sigma);
    if uneven && o.runs.len() > 2 {
        add(t!("Predicho ± 1,96·desviación del subgrupo"), o.group_std, 1.96 * o.group_std);
    }
    add(t!("Intervalo de predicción exacto al 95 %"), (s.fit.mse * (1.0 + o.leverage)).sqrt(), exact_half(s, o));
    out.tables.push(table);
    out.tables.push(limits);
    out.metrics.push(Metric::new("optimum", t!("Predicho en el óptimo"), predicted));
    let conditions = o.choices.iter().filter(|c| c.levels.len() < d.factors[c.factor].levels.len()).map(|c| format!("{} = {}", d.factors[c.factor].name, level_names(d, c))).collect::<Vec<_>>().join("; ");
    out.interpretation.push(if conditions.is_empty() {
        t!("Ningún factor obliga a elegir un nivel concreto: todas las condiciones dan resultados equivalentes.").into()
    } else if o.runs.is_empty() {
        tf!("Condiciones óptimas: {}. Ninguna corrida se hizo en ellas; el modelo predice {}, y conviene confirmarlo con ensayos.", conditions, auto(predicted))
    } else {
        tf!("Condiciones óptimas: {} (corridas: {}). Su valor predicho medio es {}, con un intervalo de {} a {} que contiene el {} de esas corridas.", conditions, o.runs.len(), auto(predicted), auto(main.low), auto(main.high), pct(main.inside, 0))
    });
}

// ------------------------------------------------------------ transformations

/// Same model on the response and on its usual transformations.
pub fn transformations(table: &Table, p: &AnovaParams, ctx: &RunContext) -> Result<AnalysisResult> {
    let mut all = Vec::new();
    let mut failed = None;
    let base = AnovaParams { simplify: false, ..p.clone() };
    for kind in Transform::ALL {
        ctx.check()?;
        match study(table, &AnovaParams { transform: kind, lambda: None, ..base.clone() }) {
            Ok(s) => all.push(s),
            Err(e) if kind == Transform::None => return Err(e),
            Err(e) => {
                failed.get_or_insert(e);
            }
        }
    }
    if all.len() == 1 {
        return Err(failed.unwrap_or_else(|| StatError::invalid(t!("La respuesta no admite ninguna transformación."))));
    }
    let mut out = AnalysisResult::new(Module::Models, tf!("Transformaciones de {}", p.response));
    out.subtitle = p.factors.join(", ");
    let names: Vec<String> = all.iter().map(|s| if s.scale.kind == Transform::BoxCox { format!("Box-Cox (λ = {})", num(s.scale.lambda, 3)) } else { s.scale.kind.label().into() }).collect();
    let mut heads = vec![(t!("Efecto"), Nf::Auto)];
    heads.extend(names.iter().map(|n| (n.as_str(), Nf::PValue)));
    let mut ps = ResultTable::new("p_values", t!("Valor p de cada efecto antes y después de transformar"), &heads);
    for (i, e) in all[0].fit.effects.iter().enumerate() {
        let mut row: Vec<Cell> = vec![all[0].data.name(&e.term).into()];
        row.extend(all.iter().map(|s| Cell::from(s.fit.effects[i].p)));
        ps.push(row);
    }
    let mut quality = ResultTable::new(
        "quality",
        t!("Calidad del modelo con cada transformación"),
        &[(t!("Transformación"), Nf::Auto), ("R²", Nf::Auto), (t!("p de normalidad de los residuos"), Nf::PValue), (t!("Asimetría estandarizada"), Nf::Auto), (t!("Curtosis estandarizada"), Nf::Auto), (t!("Menor p de Levene"), Nf::PValue)],
    );
    let labels: Vec<String> = identify(table, p.id.as_ref(), &all[0].data.rows)?.into_iter().map(|n| n.0).collect();
    let mut normal = Vec::new();
    for (s, name) in all.iter().zip(&names) {
        let e = &s.fit.residuals;
        let sum = summarize(e);
        let pn = recommended(e).map_or(f64::NAN, |r| r.1.p_value);
        let lev = (0..s.data.factors.len()).filter_map(|k| levene(&s.data.split(k, e), true).ok()).map(|l| l.1).fold(f64::NAN, f64::min);
        normal.push(pn);
        quality.push(vec![name.as_str().into(), s.fit.r_squared().into(), pn.into(), Statistic::StdSkewness.of(&sum, e).into(), Statistic::StdKurtosis.of(&sum, e).into(), lev.into()]);
        let (paper, _) = probability_paper(&format!("paper:{name}"), name, t!("Residuo"), &e.iter().copied().zip(labels.iter().cloned()).collect::<Vec<_>>());
        out.charts.push(paper);
    }
    let best = (0..all.len()).max_by(|a, b| normal[*a].total_cmp(&normal[*b])).unwrap_or(0);
    out.metrics = vec![
        Metric::new("best", t!("Residuos más normales"), names[best].as_str()),
        Metric::new("p_before", t!("p de normalidad sin transformar"), normal[0]).format(Nf::PValue).tone(tone(normal[0])),
        Metric::new("p_after", t!("p de normalidad con ella"), normal[best]).format(Nf::PValue).tone(tone(normal[best])),
    ];
    let changes: Vec<String> = all[0].fit.effects.iter().zip(&all[best].fit.effects).filter(|(a, b)| (a.p < 0.05) != (b.p < 0.05)).map(|(a, _)| all[0].data.name(&a.term)).collect();
    let status = if normal[0] >= 0.05 { Status::Ok } else if best == 0 { Status::Violated } else { Status::Warn };
    let advice = if normal[0] >= 0.05 {
        tf!("Los residuos ya son compatibles con la normalidad sin transformar ({}). No hace falta complicar el modelo.", p_value(normal[0]))
    } else if best == 0 {
        t!("Ninguna transformación mejora la normalidad de los residuos. Revisa las observaciones anómalas.").to_string()
    } else {
        tf!("«{}» es la que más acerca los residuos a la normalidad ({}, frente a {} sin transformar).", names[best], p_value(normal[best]), p_value(normal[0]))
    };
    let mut c = check("transformation", t!("Transformación recomendada"), status, advice.clone());
    if best > 0 {
        c.action = action(&tf!("ANOVA con {}", names[best]), KIND, json!({ "transform": all[best].scale.kind, "lambda": if all[best].scale.kind == Transform::BoxCox { Some(all[best].scale.lambda) } else { None } }));
    }
    out.assumptions.push(c);
    out.interpretation = vec![advice, if changes.is_empty() { t!("Las conclusiones sobre los efectos al 5 % no cambian al transformar.").into() } else { tf!("Al transformar cambia la significación al 5 % de: {}.", changes.join(", ")) }];
    out.tables = vec![ps, quality];
    Ok(out)
}

// --------------------------------------------------------------------- halves

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct HalvesParams {
    /// Factor de dos niveles que parte los datos. Vacío: el primero que los tenga.
    #[serde(default)]
    pub split: Option<String>,
    #[serde(flatten)]
    pub anova: AnovaParams,
}

/// The same analysis in each level of a two-level factor, without that factor.
pub fn halves(table: &Table, p: &HalvesParams, ctx: &RunContext) -> Result<AnalysisResult> {
    let mut factors = p.anova.factors.clone();
    let split = p.split.as_ref().filter(|s| !s.is_empty());
    factors.extend(split.filter(|s| !factors.contains(s)).cloned());
    let whole = Data::read(table, &p.anova.response, &factors)?;
    let two = |f: &&crate::factorial::FactorColumn| f.levels.len() == 2;
    let split = match split.or(whole.factors.iter().find(two).map(|f| &f.name)) {
        Some(s) => s.clone(),
        None => return Err(StatError::invalid(t!("Ningún factor tiene dos niveles, así que no se pueden partir los datos."))),
    };
    let k = whole.factors.iter().position(|f| f.name == split).unwrap_or(0);
    if whole.factors[k].levels.len() != 2 {
        return Err(StatError::invalid(tf!("«{}» tiene {} niveles; para partir los datos hace falta un factor de dos.", split, whole.factors[k].levels.len())));
    }
    if factors.len() < 2 {
        return Err(StatError::invalid(t!("Hace falta algún factor además del que parte los datos.")));
    }
    let left = Data { factors: whole.factors.iter().enumerate().filter(|(i, _)| *i != k).map(|(_, f)| f.clone()).collect(), ..whole.clone() };
    // The starting effects are the same in both halves.
    let inner = AnovaParams { excluded: p.anova.excluded.iter().filter(|e| left.find(e).is_ok()).cloned().collect(), ..p.anova.clone() };
    let mut parts = Vec::new();
    for l in 0..2 {
        ctx.check()?;
        let keep: Vec<usize> = (0..whole.n()).filter(|i| whole.factors[k].codes[*i] == l).collect();
        parts.push(study_data(whole.part(&keep, k)?, &inner)?);
    }
    let names: Vec<String> = whole.factors[k].levels.iter().map(|l| format!("{} = {l}", split)).collect();
    let mut out = AnalysisResult::new(Module::Models, tf!("ANOVA por mitades · {}", p.anova.response));
    out.subtitle = tf!("partido por {}", split);
    let mut ps = ResultTable::new("p_values", t!("Valor p de cada efecto en cada mitad"), &[(t!("Efecto"), Nf::Auto), (&names[0], Nf::PValue), (&names[1], Nf::PValue), (t!("Coinciden al 5 %"), Nf::Auto)]);
    let mut differ = Vec::new();
    for term in starting_terms(&parts[0].data, &inner)? {
        let v: Vec<Option<f64>> = parts.iter().map(|s| s.fit.p_of(&term)).collect();
        let sig: Vec<bool> = v.iter().map(|p| p.is_some_and(|p| p < 0.05)).collect();
        let name = parts[0].data.name(&term);
        if sig[0] != sig[1] {
            differ.push(name.clone());
        }
        // Effects taken out by the simplification have no p of their own.
        let cell = |p: Option<f64>| p.map_or(Cell::from(t!("fuera del modelo")), Cell::from);
        ps.push(vec![name.into(), cell(v[0]), cell(v[1]), Cell::Bool(sig[0] == sig[1])]);
    }
    let mut quality = ResultTable::new("quality", t!("Modelo de cada mitad"), &[(t!("Medida"), Nf::Auto), (&names[0], Nf::Auto), (&names[1], Nf::Auto)]);
    let pair = |f: &dyn Fn(&Study) -> Cell| parts.iter().map(f).collect::<Vec<_>>();
    let mut row = |label: &str, cells: Vec<Cell>| quality.push([vec![Cell::from(label)], cells].concat());
    row(t!("Observaciones"), pair(&|s| s.data.n().into()));
    row(t!("Modelo"), pair(&|s| s.fit.terms.iter().map(|t| s.data.name(t)).collect::<Vec<_>>().join(" + ").into()));
    row("R²", pair(&|s| s.fit.r_squared().into()));
    row(t!("Desv. típica residual"), pair(&|s| s.fit.mse.sqrt().into()));
    row(t!("p de normalidad de los residuos"), pair(&|s| recommended(&s.fit.residuals).map_or(Cell::Null, |r| r.1.p_value.into())));
    out.tables = vec![ps, quality];
    let best: Vec<Option<Optimum>> = parts.iter().map(|s| optimum(&s.data, &s.fit, inner.goal, inner.comparison, inner.confidence)).collect::<Result<_>>()?;
    if let [Some(a), Some(b)] = &best[..] {
        let mut t = ResultTable::new("optimum", t!("Condiciones óptimas de cada mitad"), &[(t!("Factor"), Nf::Auto), (&names[0], Nf::Auto), (&names[1], Nf::Auto)]);
        let mut same = true;
        for (x, y) in a.choices.iter().zip(&b.choices) {
            let (u, v) = (level_names(&parts[0].data, x), level_names(&parts[1].data, y));
            same &= x.levels.iter().any(|l| y.levels.contains(l));
            t.push(vec![parts[0].data.factors[x.factor].name.as_str().into(), u.into(), v.into()]);
        }
        let both = [(&parts[0], a), (&parts[1], b)];
        let mut line = |label: &str, f: &dyn Fn(&Study, &Optimum) -> Cell| t.push([vec![Cell::from(label)], both.iter().map(|(s, o)| f(s, o)).collect()].concat());
        line(t!("Corridas en esas condiciones"), &|_, o| o.runs.len().into());
        line(t!("Predicho medio"), &|s, o| s.scale.back(o.predicted).into());
        line(t!("Predicho - 1,96·√CM residual"), &|s, o| around(s, o, 1.96 * s.fit.mse.sqrt()).low.into());
        line(t!("Predicho + 1,96·√CM residual"), &|s, o| around(s, o, 1.96 * s.fit.mse.sqrt()).high.into());
        out.tables.push(t);
        out.interpretation.push(if same { t!("Las dos mitades llevan a condiciones óptimas compatibles.").into() } else { tf!("Las condiciones óptimas cambian con {}: conviene elegirlas por separado.", split) });
    }
    out.interpretation.insert(0, if differ.is_empty() { t!("Los mismos efectos son significativos al 5 % en las dos mitades.").into() } else { tf!("La significación al 5 % no coincide en: {}. Con la mitad de los datos cada análisis tiene menos potencia, así que un efecto débil puede dejar de verse.", differ.join(", ")) });
    for (s, name) in parts.iter().zip(&names) {
        let mut own = AnalysisResult::new(Module::Models, "");
        mean_results(&mut own, s, &inner, &s.scale.name(&p.anova.response));
        for mut c in own.charts.into_iter().take(6) {
            c.id = format!("{}|{name}", c.id);
            c.title = format!("{} ({name})", c.title);
            out.charts.push(c);
        }
        out.metrics.push(Metric::new(&format!("r2:{name}"), &format!("R² · {name}"), s.fit.r_squared()));
        out.metrics.push(Metric::new(&format!("sigma:{name}"), &tf!("Desv. residual · {}", name), s.fit.mse.sqrt()));
    }
    Ok(out)
}

// -------------------------------------------------------------------- balance

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct BalanceParams {
    /// Columnas con los órdenes de ejecución que se comparan.
    pub orders: Vec<String>,
    /// Factores del diseño.
    pub factors: Vec<String>,
    /// Valor p que deben superar todos los factores.
    #[serde(default = "default_limit")]
    pub limit: f64,
}

fn default_limit() -> f64 {
    0.3
}

/// p-values of the simple effects of every factor on an order of execution.
pub fn order_balance(d: &Data) -> Result<Vec<f64>> {
    Ok(Fit::new(d, &d.terms(1))?.effects.iter().map(|e| e.p).collect())
}

/// Checks that the random orders are not related with the factors.
pub fn balance(table: &Table, p: &BalanceParams) -> Result<AnalysisResult> {
    check_alpha(p.limit)?;
    if p.orders.is_empty() {
        return Err(StatError::invalid(t!("Elige al menos una columna de orden.")));
    }
    let all: Vec<Vec<f64>> = p.orders.iter().map(|o| order_balance(&Data::read(table, o, &p.factors)?)).collect::<Result<_>>()?;
    let least: Vec<f64> = all.iter().map(|v| v.iter().copied().fold(f64::INFINITY, f64::min)).collect();
    let best = (0..least.len()).max_by(|a, b| least[*a].total_cmp(&least[*b])).unwrap_or(0);
    let valid: Vec<&str> = p.orders.iter().zip(&least).filter(|x| *x.1 > p.limit).map(|x| x.0.as_str()).collect();
    let mut out = AnalysisResult::new(Module::Models, t!("Balance del orden de ejecución"));
    out.subtitle = p.factors.join(", ");
    out.metrics = vec![Metric::new("best", t!("Orden más equilibrado"), p.orders[best].as_str()), Metric::new("least_p", t!("Su menor valor p"), least[best]).format(Nf::PValue), Metric::new("valid", t!("Órdenes válidos"), valid.len()).format(Nf::Integer)];
    let mut heads = vec![(t!("Factor"), Nf::Auto)];
    heads.extend(p.orders.iter().map(|o| (o.as_str(), Nf::PValue)));
    let mut t = ResultTable::new("balance", t!("Valor p de cada factor en el ANOVA de cada orden"), &heads);
    for (i, f) in p.factors.iter().enumerate() {
        t.push([vec![Cell::from(f.as_str())], all.iter().map(|v| v[i].into()).collect()].concat());
    }
    t.push([vec![Cell::from(tf!("Válido (todos > {})", num(p.limit, 2)))], least.iter().map(|v| Cell::Bool(*v > p.limit)).collect()].concat());
    out.tables.push(t);
    out.interpretation.push(if valid.is_empty() {
        tf!("Ningún orden supera {} en todos los factores. Genera más órdenes aleatorios.", num(p.limit, 2))
    } else {
        tf!("{} no está relacionado con ningún factor: su menor valor p es {}. Ordena la tabla por esa columna para ejecutar el experimento.", p.orders[best], num(least[best], 3))
    });
    Ok(out)
}
