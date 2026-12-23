//! Regression and multivariate analyses: parameters in, displayable result out.

use stataxis_core::{t, tf};
use crate::cluster::{self, Linkage};
use crate::formula::{Design, Formula};
use crate::linear::LinearFit;
use crate::anova::fit_summary;
use crate::{effects, linear, logistic, pca, regularized};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;
use stataxis_core::format::{auto, num, p_value, pct};
use stataxis_core::table::ColumnData;
use stataxis_core::{
    AnalysisResult, AssumptionCheck, Band, BarSeries, Cell, Chart, ChartData, Column, LineSeries, Marker, Metric, Module,
    NumberFormat as Nf, PointSet, QuickAction, Result, ResultTable, RunContext, Section, StatError, Status, Table,
};
use stataxis_stats::descriptive::{box_group, mean, shape, std_dev};
use stataxis_stats::dist::{chi2_sf, t_quantile};
use stataxis_stats::normality::{qq_plot, recommended};

fn default_alpha() -> f64 {
    0.05
}
fn default_l1() -> f64 {
    0.5
}
fn default_folds() -> usize {
    10
}
fn default_threshold() -> f64 {
    0.5
}
fn yes() -> bool {
    true
}
fn default_k() -> usize {
    3
}
fn default_min_points() -> usize {
    5
}

pub(crate) fn check(key: &str, name: &str, status: Status, explanation: impl Into<String>) -> AssumptionCheck {
    AssumptionCheck {
        key: key.into(),
        name: name.into(),
        status,
        statistic: None,
        p_value: None,
        explanation: explanation.into(),
        action: None,
    }
}

fn scatter(points: Vec<PointSet>, lines: Vec<LineSeries>, bands: Vec<Band>, markers: Vec<Marker>) -> ChartData {
    ChartData::Scatter { points, lines, bands, markers, vectors: vec![] }
}

pub(crate) fn check_alpha(alpha: f64) -> Result<()> {
    if alpha > 0.0 && alpha < 0.5 {
        Ok(())
    } else {
        Err(StatError::invalid(t!("El nivel de significación debe estar entre 0 y 0,5.")))
    }
}

/// Sorts both vectors by the first one.
fn by_x(x: &[f64], ys: &[&[f64]]) -> (Vec<f64>, Vec<Vec<f64>>) {
    let mut o: Vec<usize> = (0..x.len()).collect();
    o.sort_by(|a, b| x[*a].total_cmp(&x[*b]));
    (o.iter().map(|i| x[*i]).collect(), ys.iter().map(|y| o.iter().map(|i| y[*i]).collect()).collect())
}

/// Moving average used as a visual guide in the residual plots.
fn smooth(x: &[f64], y: &[f64]) -> LineSeries {
    let (x, ys) = by_x(x, &[y]);
    let n = x.len();
    let w = (n / 5).max(3).min(n);
    let points = 40.min(n - w + 1);
    let (mut sx, mut sy) = (Vec::new(), Vec::new());
    for i in 0..points {
        let s = if points == 1 { 0 } else { i * (n - w) / (points - 1) };
        sx.push(mean(&x[s..s + w]));
        sy.push(mean(&ys[0][s..s + w]));
    }
    LineSeries::new(t!("Tendencia"), &sx, &sy)
}

// -------------------------------------------------------------- regression

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RegressionMethod {
    /// Mínimos cuadrados ordinarios.
    #[default]
    Ols,
    /// Mínimos cuadrados ponderados por la columna `weights`.
    Wls,
    /// Penalización L2 con validación cruzada.
    Ridge,
    /// Penalización L1 con validación cruzada.
    Lasso,
    /// Mezcla de L1 y L2 según `l1_ratio`.
    ElasticNet,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct RegressionParams {
    /// Fórmula del modelo, por ejemplo `y ~ x1 + x2 + C(region) + I(x1^2) + x1:x2`.
    pub formula: String,
    #[serde(default)]
    pub method: RegressionMethod,
    /// Columna de pesos positivos (solo WLS).
    #[serde(default)]
    pub weights: Option<String>,
    /// Errores estándar robustos a heterocedasticidad (HC3).
    #[serde(default)]
    pub hc3: bool,
    #[serde(default = "default_alpha")]
    pub alpha: f64,
    /// Proporción L1 de ElasticNet (0 = Ridge, 1 = Lasso).
    #[serde(default = "default_l1")]
    pub l1_ratio: f64,
    /// Particiones de la validación cruzada.
    #[serde(default = "default_folds")]
    pub folds: usize,
}

pub fn regression(t: &Table, p: &RegressionParams, ctx: &RunContext) -> Result<AnalysisResult> {
    check_alpha(p.alpha)?;
    let f = Formula::parse(&p.formula)?;
    let d = f.design(t)?;
    match p.method {
        RegressionMethod::Ols | RegressionMethod::Wls => linear_result(t, p, d, ctx),
        _ => regularized_result(p, &d, ctx),
    }
}

/// Data of the model with the weights, without the rows that lack one.
fn weighted(t: &Table, p: &RegressionParams, d: Design) -> Result<(Design, Option<Vec<f64>>)> {
    let mut d = d;
    let weights: Option<Vec<f64>> = if p.method == RegressionMethod::Wls {
        let name = p
            .weights
            .as_ref()
            .filter(|w| !w.is_empty())
            .ok_or_else(|| StatError::invalid(t!("WLS necesita una columna de pesos.")))?;
        let w = t.numeric(name)?;
        let keep: Vec<usize> = (0..d.n()).filter(|i| w[d.rows[*i]].is_finite()).collect();
        if keep.len() < d.n() {
            d = Design {
                x: faer::Mat::from_fn(keep.len(), d.p(), |i, j| d.x[(keep[i], j)]),
                y: keep.iter().map(|i| d.y[*i]).collect(),
                rows: keep.iter().map(|i| d.rows[*i]).collect(),
                names: d.names,
                response: d.response,
                intercept: d.intercept,
                owner: d.owner,
            };
        }
        Some(d.rows.iter().map(|r| w[*r]).collect())
    } else {
        None
    };
    Ok((d, weights))
}

/// The fit alone, for the columns that are saved in the table.
pub fn linear_fit(t: &Table, p: &RegressionParams) -> Result<(Design, LinearFit)> {
    let (d, w) = weighted(t, p, Formula::parse(&p.formula)?.design(t)?)?;
    let f = linear::fit(&d, w.as_deref(), p.hc3, p.alpha)?;
    Ok((d, f))
}

fn linear_result(t: &Table, p: &RegressionParams, d: Design, ctx: &RunContext) -> Result<AnalysisResult> {
    let (d, weights) = weighted(t, p, d)?;
    let fit = linear::fit(&d, weights.as_deref(), p.hc3, p.alpha)?;
    ctx.check()?;
    let name = if weights.is_some() { t!("Regresión WLS") } else { t!("Regresión OLS") };
    let mut out = AnalysisResult::new(Module::Models, format!("{name} · {}", d.response));
    out.subtitle = p.formula.trim().to_string();
    let loo: Vec<f64> = (0..d.n()).map(|i| fit.residuals[i] / (1.0 - fit.leverage[i]).max(1e-12)).collect();
    let rmse = |e: &[f64]| (e.iter().map(|v| v * v).sum::<f64>() / e.len() as f64).sqrt();
    let my = mean(&d.y);
    let sst: f64 = d.y.iter().map(|y| (y - my).powi(2)).sum();
    let r2_pred = 1.0 - loo.iter().map(|v| v * v).sum::<f64>() / sst;
    out.metrics = vec![
        Metric::new("r2", "R²", fit.r_squared),
        Metric::new("adj_r2", t!("R² ajustado"), fit.adj_r_squared),
        Metric::new("f", "F", fit.f_statistic),
        Metric::new("f_p", "p (F)", fit.f_p_value).format(Nf::PValue),
        Metric::new("sigma", t!("Error est. residual"), fit.sigma),
        Metric::new("aic", "AIC", fit.aic),
        Metric::new("bic", "BIC", fit.bic),
        Metric::new("n", t!("Observaciones"), fit.n).format(Nf::Integer),
    ];
    out.assumptions = linear_assumptions(p, &d, &fit);

    let level = pct(1.0 - p.alpha, 0);
    let mut coef = ResultTable::new(
        "coefficients",
        if p.hc3 { t!("Coeficientes (errores robustos HC3)") } else { t!("Coeficientes") },
        &[
            (t!("Término"), Nf::Auto),
            (t!("Estimación"), Nf::Auto),
            (t!("Error est."), Nf::Auto),
            ("t", Nf::Auto),
            (t!("Valor p"), Nf::PValue),
            (&tf!("IC {} inf.", level), Nf::Auto),
            (&tf!("IC {} sup.", level), Nf::Auto),
            ("VIF", Nf::Auto),
        ],
    );
    for c in &fit.coefficients {
        coef.push(vec![
            c.name.as_str().into(),
            c.estimate.into(),
            c.std_error.into(),
            c.t.into(),
            c.p_value.into(),
            c.ci_low.into(),
            c.ci_high.into(),
            c.vif.into(),
        ]);
    }
    out.tables.push(coef);
    let mut diag = ResultTable::new("diagnostics", t!("Contrastes sobre los residuos"), &[(t!("Contraste"), Nf::Auto), (t!("Estadístico"), Nf::Auto), (t!("Valor p"), Nf::PValue)])
        .section(Section::Diagnostics);
    diag.push(vec!["Breusch-Pagan (Koenker)".into(), fit.breusch_pagan.into(), fit.breusch_pagan_p.into()]);
    if let Ok((test, r)) = recommended(&fit.studentized) {
        diag.push(vec![tf!("Normalidad ({})", test).into(), r.statistic.into(), r.p_value.into()]);
    }
    diag.push(vec!["Durbin-Watson".into(), fit.durbin_watson.into(), Cell::Null]);
    out.tables.push(diag);
    let mut order: Vec<usize> = (0..d.n()).collect();
    order.sort_by(|a, b| fit.cooks_distance[*b].total_cmp(&fit.cooks_distance[*a]));
    let mut inf = ResultTable::new(
        "influence",
        t!("Observaciones más influyentes"),
        &[
            (t!("Fila"), Nf::Integer),
            (t!("Observado"), Nf::Auto),
            (t!("Ajustado"), Nf::Auto),
            (t!("IC media inf."), Nf::Auto),
            (t!("IC media sup."), Nf::Auto),
            (t!("IP inf."), Nf::Auto),
            (t!("IP sup."), Nf::Auto),
            (t!("Residuo est."), Nf::Auto),
            (t!("Apalancamiento"), Nf::Auto),
            (t!("Distancia de Cook"), Nf::Auto),
        ],
    )
    .section(Section::Diagnostics);
    for i in order.into_iter().take(15) {
        inf.push(vec![
            t.row_number(d.rows[i]).into(),
            d.y[i].into(),
            fit.fitted[i].into(),
            fit.mean_ci.0[i].into(),
            fit.mean_ci.1[i].into(),
            fit.prediction_ci.0[i].into(),
            fit.prediction_ci.1[i].into(),
            fit.studentized[i].into(),
            fit.leverage[i].into(),
            fit.cooks_distance[i].into(),
        ]);
    }
    out.tables.push(inf);
    let mut val = ResultTable::new("validation", t!("Error dentro y fuera de muestra"), &[(t!("Medida"), Nf::Auto), (t!("Ajuste"), Nf::Auto), (t!("Dejando uno fuera"), Nf::Auto)])
        .section(Section::Validation);
    let mae = |e: &[f64]| e.iter().map(|v| v.abs()).sum::<f64>() / e.len() as f64;
    val.push(vec!["RMSE".into(), rmse(&fit.residuals).into(), rmse(&loo).into()]);
    val.push(vec!["MAE".into(), mae(&fit.residuals).into(), mae(&loo).into()]);
    val.push(vec!["R²".into(), fit.r_squared.into(), r2_pred.into()]);
    out.tables.push(val);

    linear_charts(&mut out, &d, &fit, &loo);
    linear_text(&mut out, p, &d, &fit, r2_pred);
    out.equation = effects::equation(&d.response, d.names.iter().map(String::as_str).zip(fit.coefficients.iter().map(|c| c.estimate)));
    effects::describe(&mut out, t, &Formula::parse(&p.formula)?, &d, &fit, p.alpha)?;
    if weights.is_none() {
        out.payload = json!({ "fit": fit_summary(&out.title, &out.subtitle, "models.regression", &d.response, &d.y, &fit.fitted, d.p()) });
    }
    Ok(out)
}

fn linear_charts(out: &mut AnalysisResult, d: &Design, f: &LinearFit, loo: &[f64]) {
    let n = d.n();
    let simple = d.p() == 2 && d.intercept && !d.names[1].contains('[');
    if simple {
        let x: Vec<f64> = (0..n).map(|i| d.x[(i, 1)]).collect();
        let (sx, s) = by_x(&x, &[&f.fitted, &f.mean_ci.0, &f.mean_ci.1, &f.prediction_ci.0, &f.prediction_ci.1]);
        out.charts.push(
            Chart::new(
                "fit",
                t!("Recta ajustada con bandas de confianza y predicción"),
                scatter(
                    vec![PointSet::new(t!("Observaciones"), &x, &d.y)],
                    vec![LineSeries::new(t!("Ajuste"), &sx, &s[0])],
                    vec![Band::new(t!("Predicción"), &sx, &s[3], &s[4]), Band::new(t!("Confianza"), &sx, &s[1], &s[2])],
                    vec![],
                ),
            )
            .labels(&d.names[1], &d.response),
        );
    }
    let bounds = |v: &[f64]| v.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), x| (a.min(*x), b.max(*x)));
    let (lo, hi) = bounds(&f.fitted);
    let identity = || LineSeries::new(t!("Predicción perfecta"), &[lo, hi], &[lo, hi]).dashed();
    let (sx, s) = by_x(&f.fitted, &[&f.prediction_ci.0, &f.prediction_ci.1]);
    out.charts.push(
        Chart::new(
            "observed_fitted",
            t!("Observado frente a ajustado"),
            scatter(
                vec![PointSet::new(t!("Observaciones"), &f.fitted, &d.y)],
                vec![identity()],
                if simple { vec![] } else { vec![Band::new(t!("Intervalo de predicción"), &sx, &s[0], &s[1])] },
                vec![],
            ),
        )
        .labels(t!("Ajustado"), &d.response),
    );
    let slopes: Vec<_> = f.coefficients.iter().skip(usize::from(d.intercept)).take(25).collect();
    if slopes.len() > 1 {
        out.charts.push(
            Chart::new(
                "t_values",
                t!("Peso de cada término (|t|)"),
                ChartData::Bar {
                    categories: slopes.iter().map(|c| c.name.clone()).collect(),
                    series: vec![BarSeries { name: "|t|".into(), values: slopes.iter().map(|c| c.t.abs()).collect(), ..Default::default() }],
                    horizontal: true,
                    stacked: false,
                    markers: vec![Marker::x(t_quantile(0.975, f.df_residual), t!("Significativo al 5 %"))],
                    lines: vec![],
                },
            )
            .labels("|t|", ""),
        );
    }
    out.charts.push(
        Chart::new(
            "resid_fitted",
            t!("Residuos frente a ajustados"),
            scatter(vec![PointSet::new(t!("Residuos"), &f.fitted, &f.residuals)], vec![smooth(&f.fitted, &f.residuals)], vec![], vec![Marker::y(0.0, "")]),
        )
        .labels(t!("Ajustado"), t!("Residuo"))
        .section(Section::Diagnostics),
    );
    let q = qq_plot(&f.studentized);
    out.charts.push(
        Chart::new(
            "qq",
            t!("QQ-plot de los residuos estudentizados"),
            scatter(
                vec![PointSet::new(t!("Residuos"), &q.theoretical, &q.sample)],
                vec![LineSeries::new(t!("Referencia"), &q.theoretical, &q.line).dashed()],
                vec![Band::new(t!("Banda 95%"), &q.theoretical, &q.lower, &q.upper)],
                vec![],
            ),
        )
        .labels(t!("Cuantiles teóricos"), t!("Residuo estudentizado"))
        .section(Section::Diagnostics),
    );
    let scale: Vec<f64> = f.studentized.iter().map(|r| r.abs().sqrt()).collect();
    out.charts.push(
        Chart::new(
            "scale_location",
            t!("Escala-localización"),
            scatter(vec![PointSet::new(t!("Residuos"), &f.fitted, &scale)], vec![smooth(&f.fitted, &scale)], vec![], vec![]),
        )
        .labels(t!("Ajustado"), t!("√|residuo estudentizado|"))
        .section(Section::Diagnostics),
    );
    // Contours of Cook's distance: r = ±sqrt(D p (1-h) / h).
    let (_, max_h) = bounds(&f.leverage);
    let (min_r, max_r) = bounds(&f.studentized);
    let mut contours = Vec::new();
    for level in [0.5, 1.0] {
        for sign in [-1.0, 1.0] {
            let (mut x, mut y) = (Vec::new(), Vec::new());
            for i in 1..=60 {
                let h = max_h * 1.05 * f64::from(i) / 60.0;
                let r = sign * (level * d.p() as f64 * (1.0 - h).max(0.0) / h).sqrt();
                if r >= min_r.min(-2.0) * 1.2 && r <= max_r.max(2.0) * 1.2 {
                    x.push(h);
                    y.push(r);
                }
            }
            if x.len() > 1 {
                contours.push(LineSeries::new(&format!("Cook = {}", num(level, 1)), &x, &y).dashed());
            }
        }
    }
    out.charts.push(
        Chart::new(
            "leverage",
            t!("Residuos frente a apalancamiento"),
            scatter(vec![PointSet::new(t!("Observaciones"), &f.leverage, &f.studentized)], contours, vec![], vec![Marker::y(0.0, "")]),
        )
        .labels(t!("Apalancamiento"), t!("Residuo estudentizado"))
        .section(Section::Diagnostics),
    );
    let predicted: Vec<f64> = d.y.iter().zip(loo).map(|(y, e)| y - e).collect();
    out.charts.push(
        Chart::new(
            "loo",
            t!("Observado frente a predicho dejando cada fila fuera"),
            scatter(vec![PointSet::new(t!("Observaciones"), &predicted, &d.y)], vec![identity()], vec![], vec![]),
        )
        .labels(t!("Predicho sin usar la fila"), &d.response)
        .section(Section::Validation),
    );
}

pub(crate) fn action(label: &str, kind: &str, params: serde_json::Value) -> Option<QuickAction> {
    Some(QuickAction { label: label.into(), kind: kind.into(), params, filter: None })
}

fn linear_assumptions(p: &RegressionParams, d: &Design, f: &LinearFit) -> Vec<AssumptionCheck> {
    const KIND: &str = "models.regression";
    let mut out = Vec::new();
    // Homoscedasticity.
    let bp = f.breusch_pagan_p;
    let mut c = if bp.is_nan() || bp >= p.alpha {
        check("homoscedasticity", t!("Homocedasticidad"), Status::Ok, tf!("Breusch-Pagan no detecta varianza cambiante ({}).", p_value(bp)))
    } else if p.hc3 {
        check(
            "homoscedasticity",
            t!("Homocedasticidad"),
            Status::Warn,
            tf!("La varianza de los residuos cambia ({}), pero los errores estándar HC3 ya lo tienen en cuenta. Los intervalos de predicción siguen suponiendo varianza constante.", p_value(bp)),
        )
    } else {
        let mut c = check(
            "homoscedasticity",
            t!("Homocedasticidad"),
            Status::Violated,
            tf!("Breusch-Pagan detecta varianza cambiante ({}): los errores estándar clásicos no son fiables.", p_value(bp)),
        );
        c.action = action(t!("Usar errores robustos HC3"), KIND, json!({ "hc3": true }));
        c
    };
    (c.statistic, c.p_value) = (Some(f.breusch_pagan).filter(|v| v.is_finite()), Some(bp).filter(|v| v.is_finite()));
    out.push(c);
    // Normality of the residuals.
    if let Ok((test, r)) = recommended(&f.studentized) {
        let (skew, kurt) = shape(&f.studentized);
        let mut c = if r.p_value >= p.alpha {
            check("normality", t!("Normalidad de los residuos"), Status::Ok, tf!("{} no detecta desviaciones de la normalidad ({}).", test, p_value(r.p_value)))
        } else if d.n() >= 50 && skew.abs() < 1.0 && kurt.abs() < 4.0 {
            check(
                "normality",
                t!("Normalidad de los residuos"),
                Status::Warn,
                tf!("{} rechaza la normalidad ({}), con poca asimetría ({}). Con n = {} los coeficientes siguen siendo fiables; los intervalos de predicción, menos.", test, p_value(r.p_value), num(skew, 2), d.n()),
            )
        } else {
            let mut c = check(
                "normality",
                t!("Normalidad de los residuos"),
                Status::Violated,
                tf!("{} rechaza la normalidad ({}; asimetría {}). Los valores p y los intervalos son aproximados.", test, p_value(r.p_value), num(skew, 2)),
            );
            if skew > 1.0 && d.y.iter().all(|y| *y > 0.0) && !d.response.contains('(') {
                if let Some((left, right)) = p.formula.split_once('~') {
                    c.action = action(t!("Modelizar el logaritmo de la respuesta"), KIND, json!({ "formula": format!("log({}) ~{right}", left.trim()) }));
                }
            }
            c
        };
        (c.statistic, c.p_value) = (Some(r.statistic), Some(r.p_value));
        out.push(c);
    }
    // Serial correlation.
    let dw = f.durbin_watson;
    let mut c = if (1.5..=2.5).contains(&dw) {
        check("independence", t!("Independencia de los residuos"), Status::Ok, tf!("Durbin-Watson = {}, cercano a 2: sin autocorrelación apreciable entre filas consecutivas.", num(dw, 2)))
    } else {
        check(
            "independence",
            t!("Independencia de los residuos"),
            if (1.0..=3.0).contains(&dw) { Status::Warn } else { Status::Violated },
            tf!("Durbin-Watson = {}: los residuos consecutivos están correlacionados. Si las filas siguen un orden temporal, usa un modelo de series con regresores (ARIMAX).", num(dw, 2)),
        )
    };
    c.statistic = Some(dw).filter(|v| v.is_finite());
    out.push(c);
    // Collinearity.
    if let Some(worst) = f.coefficients.iter().filter(|c| c.vif.is_some()).max_by(|a, b| a.vif.unwrap_or(0.0).total_cmp(&b.vif.unwrap_or(0.0))) {
        let v = worst.vif.unwrap_or(1.0);
        let mut c = if v < 5.0 {
            check("collinearity", t!("Multicolinealidad"), Status::Ok, tf!("VIF máximo de {} ({}).", num(v, 2), worst.name))
        } else {
            let mut c = check(
                "collinearity",
                t!("Multicolinealidad"),
                if v < 10.0 { Status::Warn } else { Status::Violated },
                tf!("«{}» tiene un VIF de {}: su efecto se confunde con el de otros predictores y su intervalo se ensancha.", worst.name, num(v, 1)),
            );
            c.action = action(t!("Estabilizar con Ridge"), KIND, json!({ "method": "ridge" }));
            c
        };
        c.statistic = Some(v);
        out.push(c);
    }
    // Influence.
    let limit = 4.0 / d.n() as f64;
    let over = f.cooks_distance.iter().filter(|c| **c > 1.0).count();
    let mild = f.cooks_distance.iter().filter(|c| **c > limit).count();
    let max = f.cooks_distance.iter().copied().fold(0.0, f64::max);
    let mut c = if over > 0 {
        check("influence", t!("Observaciones influyentes"), Status::Violated, tf!("{} observaciones superan una distancia de Cook de 1 y pueden dominar el ajuste. Revisa la tabla de influencia.", over))
    } else if max > 0.5 {
        check("influence", t!("Observaciones influyentes"), Status::Warn, tf!("La distancia de Cook máxima es {}: hay al menos una fila con mucha influencia.", num(max, 2)))
    } else {
        check("influence", t!("Observaciones influyentes"), Status::Ok, tf!("Ninguna fila domina el ajuste (Cook máxima {}; {} por encima de 4/n).", num(max, 3), mild))
    };
    c.statistic = Some(max);
    out.push(c);
    out
}

fn linear_text(out: &mut AnalysisResult, p: &RegressionParams, d: &Design, f: &LinearFit, r2_pred: f64) {
    let text = &mut out.interpretation;
    if f.f_p_value.is_finite() {
        text.push(tf!("El modelo explica el {} de la variabilidad de {} y {} (F = {}, {}).", pct(f.r_squared, 1), d.response, if f.f_p_value < p.alpha { t!("es significativo en conjunto") } else { t!("no mejora de forma significativa a la media") }, num(f.f_statistic, 2), p_value(f.f_p_value)));
    }
    let mut terms: Vec<_> = f.coefficients.iter().skip(usize::from(d.intercept)).collect();
    terms.sort_by(|a, b| b.t.abs().total_cmp(&a.t.abs()));
    for c in terms.iter().filter(|c| c.p_value < p.alpha).take(4) {
        let verb = if c.estimate > 0.0 { t!("sube") } else { t!("baja") };
        text.push(match c.name.strip_suffix(']').and_then(|s| s.split_once('[')) {
            Some((var, level)) if !c.name.contains(':') => tf!("En «{}» ({}), {} {} {} de media respecto a la categoría de referencia, a igualdad del resto (IC de {} a {}).", level, var, d.response, verb, auto(c.estimate.abs()), auto(c.ci_low), auto(c.ci_high)),
            _ => tf!("Por cada unidad adicional de {}, {} {} {} de media, a igualdad del resto (IC de {} a {}).", c.name, d.response, verb, auto(c.estimate.abs()), auto(c.ci_low), auto(c.ci_high)),
        });
    }
    let weak: Vec<&str> = terms.iter().filter(|c| c.p_value >= p.alpha).map(|c| c.name.as_str()).take(6).collect();
    if !weak.is_empty() {
        text.push(tf!("Sin evidencia suficiente de efecto propio: {}.", weak.join(", ")));
    }
    text.push(tf!("Al predecir filas no usadas en el ajuste, el R² es {}{}.", num(r2_pred, 3), if f.r_squared - r2_pred > 0.1 { t!(", bastante menor que el del ajuste: hay indicios de sobreajuste") } else { t!(", similar al del ajuste") }));
}

fn regularized_result(p: &RegressionParams, d: &Design, ctx: &RunContext) -> Result<AnalysisResult> {
    if !d.intercept {
        return Err(StatError::invalid(t!("Los modelos regularizados se ajustan siempre con intercepto; quita «- 1» de la fórmula.")));
    }
    let (label, l1) = match p.method {
        RegressionMethod::Ridge => ("Ridge", 0.0),
        RegressionMethod::Lasso => ("Lasso", 1.0),
        _ => ("ElasticNet", p.l1_ratio),
    };
    let names = &d.names[1..];
    let x: Vec<Vec<f64>> = (1..d.p()).map(|j| (0..d.n()).map(|i| d.x[(i, j)]).collect()).collect();
    let fit = regularized::fit(&x, &d.y, l1, p.folds, 80, ctx)?;
    let best = &fit.path[fit.best];
    let one = &fit.path[fit.one_se];
    let fitted: Vec<f64> = (0..d.n())
        .map(|i| best.intercept + best.coefficients.iter().zip(&x).map(|(b, x)| b * x[i]).sum::<f64>())
        .collect();
    let my = mean(&d.y);
    let sst: f64 = d.y.iter().map(|y| (y - my).powi(2)).sum();
    let sse: f64 = d.y.iter().zip(&fitted).map(|(a, b)| (a - b).powi(2)).sum();
    let r2 = 1.0 - sse / sst;
    let r2_cv = 1.0 - best.cv_mean * d.n() as f64 / sst;
    let mut out = AnalysisResult::new(Module::Models, tf!("Regresión {} · {}", label, d.response));
    out.subtitle = p.formula.trim().to_string();
    out.metrics = vec![
        Metric::new("lambda", t!("λ óptimo"), best.lambda),
        Metric::new("r2", t!("R² (ajuste)"), r2),
        Metric::new("r2_cv", t!("R² (validación cruzada)"), r2_cv),
        Metric::new("rmse_cv", t!("RMSE (validación cruzada)"), best.cv_mean.sqrt()),
        Metric::new("nonzero", t!("Términos activos"), best.nonzero).format(Nf::Integer),
        Metric::new("n", t!("Observaciones"), d.n()).format(Nf::Integer),
    ];
    let mut order: Vec<usize> = (0..names.len()).collect();
    let weight: Vec<f64> = best.coefficients.iter().zip(&x).map(|(b, x)| b * std_dev(x)).collect();
    order.sort_by(|a, b| weight[*b].abs().total_cmp(&weight[*a].abs()));
    let mut coef = ResultTable::new(
        "coefficients",
        t!("Coeficientes penalizados"),
        &[(t!("Término"), Nf::Auto), (t!("λ óptimo"), Nf::Auto), (t!("λ parsimonioso (1 EE)"), Nf::Auto), (t!("Efecto por desv. típica"), Nf::Auto)],
    );
    coef.push(vec![t!("(Intercepto)").into(), best.intercept.into(), one.intercept.into(), Cell::Null]);
    for i in &order {
        coef.push(vec![names[*i].as_str().into(), best.coefficients[*i].into(), one.coefficients[*i].into(), weight[*i].into()]);
    }
    out.tables.push(coef);
    let lx: Vec<f64> = fit.path.iter().map(|p| p.lambda.log10()).collect();
    let (xb, xo) = (best.lambda.log10(), one.lambda.log10());
    let markers = || vec![Marker::x(xb, t!("λ óptimo")), Marker::x(xo, "λ (1 EE)")];
    out.charts.push(
        Chart::new(
            "path",
            t!("Trayectoria de los coeficientes"),
            ChartData::Line {
                series: order
                    .iter()
                    .take(20)
                    .map(|i| {
                        let s = std_dev(&x[*i]);
                        LineSeries::new(&names[*i], &lx, &fit.path.iter().map(|p| p.coefficients[*i] * s).collect::<Vec<_>>())
                    })
                    .collect(),
                bands: vec![],
                points: vec![],
                markers: markers(),
                x_axis: Default::default(),
            },
        )
        .labels("log₁₀(λ)", t!("Coeficiente por desviación típica")),
    );
    let rmse: Vec<f64> = fit.path.iter().map(|p| p.cv_mean.sqrt()).collect();
    let low: Vec<f64> = fit.path.iter().map(|p| (p.cv_mean - p.cv_se).max(0.0).sqrt()).collect();
    let high: Vec<f64> = fit.path.iter().map(|p| (p.cv_mean + p.cv_se).sqrt()).collect();
    let cv = Chart::new(
        "cv",
        tf!("Error de validación cruzada ({} particiones)", p.folds),
        ChartData::Line {
            series: vec![LineSeries::new("RMSE", &lx, &rmse)],
            bands: vec![Band::new(t!("± 1 error estándar"), &lx, &low, &high)],
            points: vec![],
            markers: markers(),
            x_axis: Default::default(),
        },
    )
    .labels("log₁₀(λ)", "RMSE");
    out.charts.push(cv.section(Section::Validation));
    out.charts.push(
        Chart::new("observed_fitted", t!("Observado frente a ajustado"), scatter(vec![PointSet::new(t!("Observaciones"), &fitted, &d.y)], vec![], vec![], vec![])).labels(t!("Ajustado"), &d.response),
    );
    let ratio = d.n() as f64 / names.len() as f64;
    out.assumptions.push(check(
        "sample_size",
        t!("Filas por término"),
        if ratio >= 10.0 { Status::Ok } else { Status::Warn },
        tf!("Hay {} filas por término candidato.", num(ratio, 1)),
    ));
    let edge = fit.best == fit.path.len() - 1 && r2 > 0.0;
    out.assumptions.push(check(
        "lambda_edge",
        t!("Rango de penalización"),
        Status::Ok,
        if edge {
            t!("El óptimo está en la menor penalización explorada: la regularización apenas aporta y OLS daría un ajuste equivalente.")
        } else {
            t!("El error de validación alcanza su mínimo dentro del rango explorado.")
        },
    ));
    out.interpretation.push(tf!("{} con λ = {} explica el {} de la variabilidad fuera de muestra ({} en el ajuste).", label, auto(best.lambda), pct(r2_cv, 1), pct(r2, 1)));
    let dropped: Vec<&str> = names.iter().zip(&best.coefficients).filter(|(_, b)| **b == 0.0).map(|(n, _)| n.as_str()).take(12).collect();
    if l1 > 0.0 {
        out.interpretation.push(if dropped.is_empty() {
            t!("Ningún término queda fuera del modelo.").into()
        } else {
            tf!("Términos descartados por la penalización: {}.", dropped.join(", "))
        });
    }
    if let Some(i) = order.first() {
        out.interpretation.push(tf!("El término con más peso es {} ({} por desviación típica).", names[*i], auto(weight[*i])));
    }
    out.interpretation.push(t!("Los coeficientes penalizados están sesgados hacia cero: sirven para predecir y seleccionar, no para contrastar hipótesis.").into());
    Ok(out)
}

// ---------------------------------------------------------------- logistic

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct LogisticParams {
    /// Fórmula con respuesta binaria, por ejemplo `compra ~ edad + C(canal)`.
    pub formula: String,
    /// Penalización L2 (0 = máxima verosimilitud).
    #[serde(default)]
    pub l2: f64,
    /// Umbral de clasificación inicial.
    #[serde(default = "default_threshold")]
    pub threshold: f64,
    #[serde(default = "default_alpha")]
    pub alpha: f64,
}

/// Recodes a two-level text response as 0/1. Returns the positive level.
fn binary_response(t: &Table, name: &str) -> Result<Option<(Table, String)>> {
    let Ok(col) = t.column(name) else { return Ok(None) };
    if !matches!(col.data, ColumnData::Categorical { .. }) {
        return Ok(None);
    }
    let f = t.factor(name)?;
    if f.levels.len() != 2 {
        return Err(StatError::invalid(tf!("La respuesta «{}» tiene {} categorías; la regresión logística necesita exactamente dos.", name, f.levels.len())));
    }
    let v: Vec<f64> = f.codes.iter().map(|c| c.map_or(f64::NAN, |c| c as f64)).collect();
    let mut out = t.clone();
    if let Some(c) = out.columns.iter_mut().find(|c| c.name == name) {
        *c = Column::numeric(name, v);
    }
    Ok(Some((out, f.levels[1].clone())))
}

/// Rows used by the model with their estimated probability.
pub fn logistic_probabilities(t: &Table, p: &LogisticParams) -> Result<(Vec<usize>, Vec<f64>)> {
    let f = Formula::parse(&p.formula)?;
    let recoded = binary_response(t, &f.response_name())?;
    let d = f.design(recoded.as_ref().map_or(t, |r| &r.0))?;
    let fit = logistic::fit(&d, p.l2, p.alpha)?;
    Ok((d.rows, fit.probabilities))
}

pub fn logistic(t: &Table, p: &LogisticParams, _ctx: &RunContext) -> Result<AnalysisResult> {
    check_alpha(p.alpha)?;
    if !(p.threshold > 0.0 && p.threshold < 1.0) {
        return Err(StatError::invalid(t!("El umbral debe estar entre 0 y 1.")));
    }
    let f = Formula::parse(&p.formula)?;
    let recoded = binary_response(t, &f.response_name())?;
    let d = f.design(recoded.as_ref().map_or(t, |r| &r.0))?;
    let positive = recoded.map_or_else(|| "1".to_string(), |r| r.1);
    let fit = logistic::fit(&d, p.l2, p.alpha)?;
    let mut out = AnalysisResult::new(Module::Models, tf!("Regresión logística · {}", d.response));
    out.subtitle = p.formula.trim().to_string();
    let c = fit.thresholds[((p.threshold * 100.0).round() as usize).min(100)];
    let accuracy = (c.tp + c.tn) / fit.n as f64;
    out.metrics = vec![
        Metric::new("auc", "AUC", fit.auc),
        Metric::new("mcfadden", t!("R² de McFadden"), fit.mcfadden),
        Metric::new("lr", t!("Razón de verosimilitud"), fit.lr_statistic),
        Metric::new("lr_p", "p (modelo)", fit.lr_p_value).format(Nf::PValue),
        Metric::new("accuracy", t!("Exactitud"), accuracy).format(Nf::Percent),
        Metric::new("aic", "AIC", fit.aic),
        Metric::new("bic", "BIC", fit.bic),
        Metric::new("n", t!("Observaciones"), fit.n).format(Nf::Integer),
    ];
    let level = pct(1.0 - p.alpha, 0);
    let mut coef = ResultTable::new(
        "coefficients",
        t!("Coeficientes y razones de ventajas"),
        &[
            (t!("Término"), Nf::Auto),
            (t!("Coeficiente"), Nf::Auto),
            (t!("Error est."), Nf::Auto),
            ("z", Nf::Auto),
            (t!("Valor p"), Nf::PValue),
            ("OR", Nf::Auto),
            (&tf!("OR {} inf.", level), Nf::Auto),
            (&tf!("OR {} sup.", level), Nf::Auto),
        ],
    );
    for c in &fit.coefficients {
        coef.push(vec![
            c.name.as_str().into(),
            c.estimate.into(),
            c.std_error.into(),
            c.z.into(),
            c.p_value.into(),
            c.odds_ratio.into(),
            c.or_low.into(),
            c.or_high.into(),
        ]);
    }
    out.tables.push(coef);
    let mut conf = ResultTable::new("confusion", &tf!("Matriz de confusión con umbral {}", num(p.threshold, 2)), &[(t!("Observado"), Nf::Auto), (t!("Predicho 0"), Nf::Integer), (t!("Predicho 1"), Nf::Integer)])
        .section(Section::Validation);
    conf.push(vec!["0".into(), c.tn.into(), c.fp.into()]);
    conf.push(vec!["1".into(), c.fn_.into(), c.tp.into()]);
    out.tables.push(conf);

    out.charts.push(
        Chart::new(
            "roc",
            tf!("Curva ROC (AUC = {})", num(fit.auc, 3)),
            ChartData::Line {
                series: vec![LineSeries::new(t!("Modelo"), &fit.roc.0, &fit.roc.1), LineSeries::new(t!("Azar"), &[0.0, 1.0], &[0.0, 1.0]).dashed()],
                bands: vec![],
                points: vec![],
                markers: vec![],
                x_axis: Default::default(),
            },
        )
        .labels(t!("Tasa de falsos positivos"), t!("Sensibilidad")),
    );
    let class = |k: f64| fit.probabilities.iter().zip(&d.y).filter(|(_, y)| **y == k).map(|(p, _)| *p).collect::<Vec<_>>();
    out.charts.push(
        Chart::new("classes", t!("Probabilidad estimada por clase observada"), ChartData::Box { groups: vec![box_group("0", &class(0.0)), box_group("1", &class(1.0))] })
            .labels(t!("Clase observada"), t!("Probabilidad")),
    );
    // Hosmer-Lemeshow groups double as the calibration curve.
    let mut order: Vec<usize> = (0..fit.n).collect();
    order.sort_by(|a, b| fit.probabilities[*a].total_cmp(&fit.probabilities[*b]));
    let groups = 10.min(fit.n / 5).max(2);
    let mut cal = ResultTable::new("calibration", t!("Calibración por grupos de riesgo"), &[(t!("Grupo"), Nf::Integer), ("n", Nf::Integer), (t!("Probabilidad media"), Nf::Auto), (t!("Frecuencia observada"), Nf::Auto)])
        .section(Section::Diagnostics);
    let (mut hl, mut cx, mut cy) = (0.0, vec![], vec![]);
    for g in 0..groups {
        let idx = &order[g * fit.n / groups..(g + 1) * fit.n / groups];
        let m = idx.len() as f64;
        let e = idx.iter().map(|i| fit.probabilities[*i]).sum::<f64>() / m;
        let o = idx.iter().map(|i| d.y[*i]).sum::<f64>() / m;
        hl += m * (o - e).powi(2) / (e * (1.0 - e)).max(1e-12);
        cal.push(vec![(g + 1).into(), idx.len().into(), e.into(), o.into()]);
        cx.push(e);
        cy.push(o);
    }
    out.tables.push(cal);
    out.charts.push(
        Chart::new("calibration", t!("Curva de calibración"), scatter(vec![PointSet::new(t!("Grupos de riesgo"), &cx, &cy)], vec![LineSeries::new(t!("Calibración perfecta"), &[0.0, 1.0], &[0.0, 1.0]).dashed(), LineSeries::new(t!("Observado"), &cx, &cy)], vec![], vec![]))
            .labels(t!("Probabilidad estimada"), t!("Frecuencia observada"))
            .section(Section::Diagnostics),
    );
    let rates = |f: &dyn Fn(&logistic::Threshold) -> f64| fit.thresholds.iter().map(f).collect::<Vec<_>>();
    let tx = rates(&|t| t.threshold);
    let safe = |a: f64, b: f64| if b > 0.0 { a / b } else { f64::NAN };
    out.charts.push(
        Chart::new(
            "threshold",
            t!("Precisión, sensibilidad y F1 según el umbral"),
            ChartData::Line {
                series: vec![
                    LineSeries::new(t!("Precisión"), &tx, &rates(&|t| safe(t.tp, t.tp + t.fp))),
                    LineSeries::new(t!("Sensibilidad"), &tx, &rates(&|t| safe(t.tp, t.tp + t.fn_))),
                    LineSeries::new("F1", &tx, &rates(&|t| safe(2.0 * t.tp, 2.0 * t.tp + t.fp + t.fn_))),
                ],
                bands: vec![],
                points: vec![],
                markers: vec![Marker::x(p.threshold, t!("Umbral"))],
                x_axis: Default::default(),
            },
        )
        .labels(t!("Umbral"), "")
        .section(Section::Validation),
    );

    let k = (d.p() - usize::from(d.intercept)).max(1) as f64;
    let epv = fit.positives.min(fit.n - fit.positives) as f64 / k;
    let mut a = check(
        "events",
        t!("Casos por predictor"),
        if epv >= 10.0 { Status::Ok } else if epv >= 5.0 { Status::Warn } else { Status::Violated },
        tf!("{} casos de la clase menos frecuente por predictor{}.", num(epv, 1), if epv >= 10.0 { "" } else { t!("; por debajo de 10 las estimaciones son inestables") }),
    );
    a.statistic = Some(epv);
    if epv < 10.0 && p.l2 == 0.0 {
        a.action = action(t!("Añadir penalización L2"), "models.logistic", json!({ "l2": 1.0 }));
    }
    out.assumptions.push(a);
    let mut a = if fit.separation {
        check("separation", t!("Separación completa"), Status::Violated, t!("Algún predictor separa casi por completo las clases: los coeficientes tienden a infinito y sus errores no son válidos."))
    } else {
        check("separation", t!("Separación completa"), Status::Ok, t!("No hay separación completa entre clases."))
    };
    if fit.separation && p.l2 == 0.0 {
        a.action = action(t!("Añadir penalización L2"), "models.logistic", json!({ "l2": 1.0 }));
    }
    out.assumptions.push(a);
    if groups > 2 {
        let pv = chi2_sf(hl, (groups - 2) as f64);
        let mut a = check(
            "calibration",
            t!("Calibración (Hosmer-Lemeshow)"),
            if pv >= p.alpha { Status::Ok } else { Status::Warn },
            if pv >= p.alpha {
                tf!("Las probabilidades estimadas concuerdan con las frecuencias observadas ({}).", p_value(pv))
            } else {
                tf!("Las probabilidades se desvían de las frecuencias observadas ({}). Prueba términos no lineales o interacciones.", p_value(pv))
            },
        );
        (a.statistic, a.p_value) = (Some(hl), Some(pv));
        out.assumptions.push(a);
    }

    let quality = match fit.auc {
        a if a >= 0.9 => t!("excelente"),
        a if a >= 0.8 => t!("buena"),
        a if a >= 0.7 => t!("aceptable"),
        a if a >= 0.6 => t!("débil"),
        _ => t!("muy pobre"),
    };
    out.interpretation.push(tf!("El modelo estima la probabilidad de {} = {}. Su capacidad para ordenar los casos es {} (AUC = {}), medida sobre los mismos datos del ajuste.", d.response, positive, quality, num(fit.auc, 3)));
    let mut terms: Vec<_> = fit.coefficients.iter().skip(usize::from(d.intercept)).filter(|c| c.p_value < p.alpha).collect();
    terms.sort_by(|a, b| b.z.abs().total_cmp(&a.z.abs()));
    for c in terms.iter().take(4) {
        out.interpretation.push(tf!("{}: {} las ventajas por {} (IC de {} a {}, {}).", c.name, if c.odds_ratio > 1.0 { t!("multiplica") } else { t!("reduce") }, num(c.odds_ratio, 3), num(c.or_low, 3), num(c.or_high, 3), p_value(c.p_value)));
    }
    if terms.is_empty() {
        out.interpretation.push(t!("Ningún predictor alcanza el nivel de significación elegido.").into());
    }
    out.payload = json!({
        "thresholds": fit.thresholds,
        "threshold": p.threshold,
        "positive": positive,
        "iterations": fit.iterations,
    });
    Ok(out)
}

// --------------------------------------------------------------------- pca

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct PcaParams {
    /// Al menos dos columnas numéricas.
    pub columns: Vec<String>,
    /// Estandarizar las variables (recomendado si tienen unidades distintas).
    #[serde(default = "yes")]
    pub standardize: bool,
    /// Columna para colorear las observaciones en el biplot.
    #[serde(default)]
    pub group: Option<String>,
}

/// Complete rows of the columns: `(row index, values by column)`.
fn complete(t: &Table, columns: &[String]) -> Result<(Vec<usize>, Vec<Vec<f64>>)> {
    let cols: Vec<&[f64]> = columns.iter().map(|c| t.numeric(c)).collect::<Result<_>>()?;
    let rows: Vec<usize> = (0..t.n_rows()).filter(|i| cols.iter().all(|c| c[*i].is_finite())).collect();
    let x = cols.iter().map(|c| rows.iter().map(|i| c[*i]).collect()).collect();
    Ok((rows, x))
}

fn split_points(x: &[f64], y: &[f64], codes: &[Option<usize>], names: &[String], missing: &str) -> Vec<PointSet> {
    let mut out = Vec::new();
    for (k, name) in names.iter().map(String::as_str).enumerate().map(|(k, n)| (Some(k), n)).chain([(None, missing)]) {
        let idx: Vec<usize> = (0..x.len()).filter(|i| codes[*i] == k).collect();
        if !idx.is_empty() {
            let pick = |v: &[f64]| idx.iter().map(|i| v[*i]).collect::<Vec<_>>();
            out.push(PointSet::new(name, &pick(x), &pick(y)));
        }
    }
    out
}

pub fn principal_components(t: &Table, p: &PcaParams, _ctx: &RunContext) -> Result<AnalysisResult> {
    let (rows, x) = complete(t, &p.columns)?;
    let r = pca::pca(&x, p.standardize)?;
    let n = rows.len();
    let k = r.ratio.len();
    let cumulative: Vec<f64> = r.ratio.iter().scan(0.0, |a, v| { *a += v; Some(*a) }).collect();
    let needed = cumulative.iter().position(|c| *c >= 0.8).map_or(k, |i| i + 1);
    let mut out = AnalysisResult::new(Module::Models, t!("Componentes principales"));
    out.subtitle = p.columns.join(", ");
    out.metrics = vec![
        Metric::new("pc1", t!("Varianza CP1"), r.ratio[0]).format(Nf::Percent),
        Metric::new("pc12", t!("Varianza CP1 + CP2"), cumulative[1.min(k - 1)]).format(Nf::Percent),
        Metric::new("needed", t!("Componentes para el 80 %"), needed).format(Nf::Integer),
        Metric::new("variables", t!("Variables"), p.columns.len()).format(Nf::Integer),
        Metric::new("n", t!("Observaciones"), n).format(Nf::Integer),
    ];
    let mut var = ResultTable::new("variance", t!("Varianza explicada"), &[(t!("Componente"), Nf::Auto), (t!("Autovalor"), Nf::Auto), (t!("Proporción"), Nf::Percent), (t!("Acumulada"), Nf::Percent)]);
    for i in 0..k {
        var.push(vec![tf!("CP{}", i + 1).into(), r.explained[i].into(), r.ratio[i].into(), cumulative[i].into()]);
    }
    out.tables.push(var);
    let shown = k.min(8);
    let labels: Vec<String> = (1..=shown).map(|i| tf!("CP{}", i)).collect();
    let mut heads = vec![(t!("Variable"), Nf::Auto)];
    heads.extend(labels.iter().map(|l| (l.as_str(), Nf::Auto)));
    let mut load = ResultTable::new("loadings", t!("Cargas"), &heads);
    for (j, name) in p.columns.iter().enumerate() {
        let mut row: Vec<Cell> = vec![name.as_str().into()];
        row.extend((0..shown).map(|c| Cell::from(r.loadings[c][j])));
        load.push(row);
    }
    out.tables.push(load);

    let codes = match &p.group {
        Some(g) => {
            let f = t.factor(g)?;
            if f.levels.len() > 12 {
                return Err(StatError::invalid(tf!("«{}» tiene {} categorías; para colorear el biplot el máximo es 12.", g, f.levels.len())));
            }
            Some((rows.iter().map(|r| f.codes[*r]).collect::<Vec<_>>(), f.levels))
        }
        None => None,
    };
    if k >= 2 {
        let (a, b) = (&r.scores[0], &r.scores[1]);
        let points = match &codes {
            Some((c, l)) => split_points(a, b, c, l, t!("Sin dato")),
            None => vec![PointSet::new(t!("Observaciones"), a, b)],
        };
        let reach = |v: &[f64]| v.iter().fold(0.0f64, |m, x| m.max(x.abs()));
        let scale = 0.8 * reach(a).min(reach(b)) / reach(&r.loadings[0]).max(reach(&r.loadings[1])).max(1e-12);
        let vectors = p.columns.iter().enumerate().map(|(j, c)| PointSet::new(c, &[r.loadings[0][j] * scale], &[r.loadings[1][j] * scale])).collect();
        out.charts.push(
            Chart::new("biplot", t!("Biplot"), ChartData::Scatter { points, lines: vec![], bands: vec![], markers: vec![], vectors })
                .labels(&tf!("CP1 ({})", pct(r.ratio[0], 1)), &tf!("CP2 ({})", pct(r.ratio[1], 1))),
        );
    }
    out.charts.push(
        Chart::new(
            "scree",
            t!("Gráfico de sedimentación"),
            ChartData::Bar {
                categories: (1..=k).map(|i| tf!("CP{}", i)).collect(),
                series: vec![BarSeries { name: t!("Proporción").into(), values: r.ratio.clone(), ..Default::default() }],
                horizontal: false,
                stacked: false,
                markers: vec![],
                lines: vec![BarSeries { name: t!("Acumulada").into(), values: cumulative.clone(), ..Default::default() }],
            },
        )
        .labels(t!("Componente"), t!("Varianza explicada")),
    );
    out.charts.push(
        Chart::new(
            "loadings",
            t!("Mapa de cargas"),
            ChartData::Heatmap { x: labels, y: p.columns.clone(), values: (0..p.columns.len()).map(|j| (0..shown).map(|c| r.loadings[c][j]).collect()).collect(), min: -1.0, max: 1.0 },
        )
        .labels(t!("Componente"), t!("Variable"))
        .section(Section::Diagnostics),
    );
    out.assumptions = pca_assumptions(p, &x);
    let top = |c: usize| {
        let mut o: Vec<usize> = (0..p.columns.len()).collect();
        o.sort_by(|a, b| r.loadings[c][*b].abs().total_cmp(&r.loadings[c][*a].abs()));
        o.iter().take(3).map(|j| format!("{} ({})", p.columns[*j], num(r.loadings[c][*j], 2))).collect::<Vec<_>>().join(", ")
    };
    out.interpretation.push(tf!("Con {} de {} componentes se conserva al menos el 80 % de la variabilidad.", needed, k));
    for c in 0..2.min(k) {
        out.interpretation.push(tf!("CP{} recoge el {} de la varianza; pesan sobre todo {}.", c + 1, pct(r.ratio[c], 1), top(c)));
    }
    Ok(out)
}

fn pca_assumptions(p: &PcaParams, x: &[Vec<f64>]) -> Vec<AssumptionCheck> {
    let (k, n) = (x.len(), x[0].len());
    let mut out = Vec::new();
    if !p.standardize {
        let s: Vec<f64> = x.iter().map(|c| std_dev(c)).collect();
        let ratio = s.iter().copied().fold(0.0, f64::max) / s.iter().copied().fold(f64::INFINITY, f64::min);
        let mut c = check(
            "scale",
            t!("Escalas comparables"),
            if ratio > 5.0 { Status::Violated } else { Status::Ok },
            tf!("La mayor desviación típica es {} veces la menor{}.", num(ratio, 1), if ratio > 5.0 { t!(": las variables de mayor escala dominan los componentes") } else { "" }),
        );
        if ratio > 5.0 {
            c.action = action(t!("Estandarizar variables"), "models.pca", json!({ "standardize": true }));
        }
        out.push(c);
    }
    let ratio = n as f64 / k as f64;
    out.push(check(
        "sample_size",
        t!("Tamaño muestral"),
        if ratio >= 5.0 { Status::Ok } else { Status::Warn },
        tf!("{} observaciones por variable.", num(ratio, 1)),
    ));
    let corr = faer::Mat::from_fn(k, k, |i, j| if i == j { 1.0 } else { stataxis_stats::correlation::pearson(&x[i], &x[j]) });
    if let (Ok(inv), Ok(l)) = (
        stataxis_stats::linalg::inverse_spd(corr.as_ref(), t!("la matriz de correlaciones")),
        stataxis_stats::linalg::cholesky(corr.as_ref(), t!("la matriz de correlaciones")),
    ) {
        let (mut r2, mut a2) = (0.0, 0.0);
        for i in 0..k {
            for j in 0..i {
                r2 += corr[(i, j)].powi(2);
                a2 += (inv[(i, j)] / (inv[(i, i)] * inv[(j, j)]).sqrt()).powi(2);
            }
        }
        let kmo = r2 / (r2 + a2);
        let log_det: f64 = 2.0 * (0..k).map(|i| l[(i, i)].ln()).sum::<f64>();
        let stat = -((n as f64) - 1.0 - (2.0 * k as f64 + 5.0) / 6.0) * log_det;
        let pv = chi2_sf(stat, (k * (k - 1)) as f64 / 2.0);
        let mut c = check(
            "correlation",
            t!("Correlación entre variables"),
            if pv >= 0.05 { Status::Violated } else if kmo < 0.5 { Status::Warn } else { Status::Ok },
            tf!("Bartlett: {}; índice KMO = {}. {}", p_value(pv), num(kmo, 2), if pv >= 0.05 { t!("Las variables apenas se correlacionan: el PCA no resume información.") } else if kmo < 0.5 { t!("La estructura común es débil.") } else { t!("Hay estructura común que resumir.") }),
        );
        (c.statistic, c.p_value) = (Some(stat), Some(pv));
        out.push(c);
    } else {
        out.push(check("correlation", t!("Correlación entre variables"), Status::Warn, t!("Hay variables que son combinación lineal exacta de otras; aparecerán componentes con varianza nula.")));
    }
    out
}

// ----------------------------------------------------------------- cluster

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ClusterMethod {
    #[default]
    Kmeans,
    Hierarchical,
    Dbscan,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ClusterParams {
    /// Columnas numéricas usadas para medir la distancia.
    pub columns: Vec<String>,
    #[serde(default)]
    pub method: ClusterMethod,
    /// Número de grupos (K-Means y jerárquico).
    #[serde(default = "default_k")]
    pub k: usize,
    /// Enlace del clustering jerárquico.
    #[serde(default)]
    pub linkage: Linkage,
    /// Radio de vecindad de DBSCAN; vacío para estimarlo.
    #[serde(default)]
    pub eps: Option<f64>,
    /// Vecinos mínimos de DBSCAN.
    #[serde(default = "default_min_points")]
    pub min_points: usize,
    /// Estandarizar las variables antes de medir distancias.
    #[serde(default = "yes")]
    pub standardize: bool,
}

/// Farthest point from the chord of a decreasing curve.
fn knee(y: &[f64]) -> usize {
    let n = y.len();
    if n < 3 {
        return 0;
    }
    let (a, b) = (y[0], y[n - 1]);
    let chord = |i: usize| a + (b - a) * i as f64 / (n - 1) as f64 - y[i];
    (0..n).max_by(|i, j| chord(*i).total_cmp(&chord(*j))).unwrap_or(0)
}

pub fn clustering(t: &Table, p: &ClusterParams, ctx: &RunContext) -> Result<AnalysisResult> {
    if p.columns.is_empty() {
        return Err(StatError::invalid(t!("Selecciona al menos una columna numérica.")));
    }
    let (_, cols) = complete(t, &p.columns)?;
    let n = cols[0].len();
    if n < 3 {
        return Err(StatError::insufficient(t!("el clustering"), 3, n));
    }
    let scaled: Vec<Vec<f64>> = cols
        .iter()
        .map(|c| {
            let (m, s) = (mean(c), std_dev(c));
            c.iter().map(|v| if p.standardize && s > 0.0 { (v - m) / s } else { *v }).collect()
        })
        .collect();
    let x: Vec<Vec<f64>> = (0..n).map(|i| scaled.iter().map(|c| c[i]).collect()).collect();
    let (title, mut charts, extra, labels): (&str, Vec<Chart>, Vec<Metric>, Vec<Option<usize>>) = match p.method {
        ClusterMethod::Kmeans => {
            let km = cluster::kmeans(&x, p.k, 10, ctx)?;
            let max_k = 10.min(n - 1).max(p.k);
            let (mut ks, mut inertia, mut sil) = (vec![], vec![], vec![]);
            for k in 1..=max_k.min(12) {
                ctx.progress(k as f64 / max_k as f64, t!("Comparando números de grupos"));
                let r = cluster::kmeans(&x, k, 4, ctx)?;
                let l: Vec<Option<usize>> = r.labels.iter().map(|l| Some(*l)).collect();
                ks.push(k as f64);
                inertia.push(r.inertia);
                sil.push(if k > 1 { cluster::silhouette(&x, &l).map_or(f64::NAN, |s| s.0) } else { f64::NAN });
            }
            let line = |id: &str, title: &str, y: &[f64], label: &str| {
                Chart::new(
                    id,
                    title,
                    ChartData::Line { series: vec![LineSeries::new(label, &ks, y)], bands: vec![], points: vec![PointSet::new(label, &ks, y)], markers: vec![Marker::x(p.k as f64, t!("k elegido"))], x_axis: Default::default() },
                )
                .labels(t!("Número de grupos"), label)
                .section(Section::Validation)
            };
            let charts = vec![line("elbow", t!("Método del codo"), &inertia, t!("Inercia")), line("silhouette_k", t!("Silueta media según k"), &sil, t!("Silueta media"))];
            ("K-Means", charts, vec![Metric::new("inertia", t!("Inercia"), km.inertia)], km.labels.into_iter().map(Some).collect())
        }
        ClusterMethod::Hierarchical => {
            if p.k < 1 || p.k > n {
                return Err(StatError::invalid(t!("El número de grupos debe estar entre 1 y el número de filas.")));
            }
            let merges = cluster::hierarchical(&x, p.linkage, ctx)?;
            let labels = cluster::cut_tree(&merges, n, p.k);
            let cut = if p.k >= 2 && p.k <= n {
                let below = if p.k < n { merges[n - 1 - p.k].height } else { 0.0 };
                (below + merges[n - p.k].height) / 2.0
            } else {
                merges[n - 2].height * 1.05
            };
            (match p.linkage { Linkage::Ward => t!("Clustering jerárquico (Ward)"), Linkage::Complete => t!("Clustering jerárquico (completo)"), Linkage::Average => t!("Clustering jerárquico (promedio)") },
                vec![dendrogram(&merges, n, cut)], vec![Metric::new("cut", t!("Altura de corte"), cut)], labels.into_iter().map(Some).collect())
        }
        ClusterMethod::Dbscan => {
            let kd = cluster::k_distances(&x, p.min_points);
            let eps = p.eps.unwrap_or_else(|| kd[knee(&kd)]);
            let labels = cluster::dbscan(&x, eps, p.min_points, ctx)?;
            let pos: Vec<f64> = (1..=kd.len()).map(|i| i as f64).collect();
            let noise = labels.iter().filter(|l| l.is_none()).count();
            let chart = Chart::new(
                "k_distance",
                tf!("Distancia al vecino {}", p.min_points),
                ChartData::Line { series: vec![LineSeries::new(t!("Distancia"), &pos, &kd)], bands: vec![], points: vec![], markers: vec![Marker::y(eps, "ε")], x_axis: Default::default() },
            )
            .labels(t!("Observaciones ordenadas"), t!("Distancia"))
            .section(Section::Validation);
            ("DBSCAN", vec![chart], vec![Metric::new("eps", "ε", eps), Metric::new("noise", t!("Ruido"), noise as f64 / n as f64).format(Nf::Percent)], labels)
        }
    };
    ctx.check()?;
    let k = labels.iter().flatten().max().map_or(0, |m| m + 1);
    let names: Vec<String> = (1..=k).map(|i| tf!("Grupo {}", i)).collect();
    let sil = cluster::silhouette(&x, &labels).map(|s| s.0);
    let mut out = AnalysisResult::new(Module::Models, title);
    out.subtitle = p.columns.join(", ");
    out.metrics = vec![Metric::new("clusters", t!("Grupos"), k).format(Nf::Integer), Metric::new("silhouette", t!("Silueta media"), sil)];
    out.metrics.extend(extra);
    out.metrics.push(Metric::new("n", t!("Observaciones"), n).format(Nf::Integer));

    let (px, py, lx, ly) = if cols.len() == 2 {
        (cols[0].clone(), cols[1].clone(), p.columns[0].clone(), p.columns[1].clone())
    } else if cols.len() == 1 {
        (cols[0].clone(), labels.iter().map(|l| l.map_or(0.0, |l| l as f64 + 1.0)).collect(), p.columns[0].clone(), t!("Grupo").to_string())
    } else {
        let r = pca::pca(&scaled, false)?;
        (r.scores[0].clone(), r.scores[1].clone(), tf!("CP1 ({})", pct(r.ratio[0], 1)), tf!("CP2 ({})", pct(r.ratio[1], 1)))
    };
    let map = Chart::new("map", t!("Mapa de grupos"), scatter(split_points(&px, &py, &labels, &names, t!("Ruido")), vec![], vec![], vec![])).labels(&lx, &ly);
    let mut heads = vec![(t!("Grupo"), Nf::Auto), ("n", Nf::Integer), (t!("Porcentaje"), Nf::Percent)];
    heads.extend(p.columns.iter().map(|c| (c.as_str(), Nf::Auto)));
    let mut centers = ResultTable::new("centers", t!("Medias por grupo"), &heads);
    let mut profile = vec![vec![0.0; p.columns.len()]; k];
    let global: Vec<(f64, f64)> = cols.iter().map(|c| (mean(c), std_dev(c))).collect();
    let mut smallest = n;
    for (g, name) in names.iter().map(String::as_str).enumerate().map(|(g, s)| (Some(g), s)).chain([(None, t!("Ruido"))]) {
        let idx: Vec<usize> = (0..n).filter(|i| labels[*i] == g).collect();
        if idx.is_empty() {
            continue;
        }
        let mut row: Vec<Cell> = vec![name.into(), idx.len().into(), (idx.len() as f64 / n as f64).into()];
        for (j, c) in cols.iter().enumerate() {
            let m = idx.iter().map(|i| c[*i]).sum::<f64>() / idx.len() as f64;
            row.push(m.into());
            if let Some(g) = g {
                profile[g][j] = if global[j].1 > 0.0 { (m - global[j].0) / global[j].1 } else { 0.0 };
                smallest = smallest.min(idx.len());
            }
        }
        centers.push(row);
    }
    out.tables.push(centers);
    out.charts.push(map);
    if k > 0 && k <= 30 {
        let reach = profile.iter().flatten().fold(0.5f64, |m, v| m.max(v.abs()));
        out.charts.push(
            Chart::new("profile", t!("Perfil de los grupos (desviaciones típicas respecto a la media)"), ChartData::Heatmap { x: p.columns.clone(), y: names.clone(), values: profile.clone(), min: -reach, max: reach })
                .labels(t!("Variable"), t!("Grupo")),
        );
    }
    out.charts.append(&mut charts);

    let mut a = match sil {
        Some(s) if s >= 0.5 => check("structure", t!("Separación de los grupos"), Status::Ok, tf!("Silueta media de {}: grupos bien separados.", num(s, 2))),
        Some(s) if s >= 0.25 => check("structure", t!("Separación de los grupos"), Status::Warn, tf!("Silueta media de {}: los grupos se solapan en parte.", num(s, 2))),
        Some(s) => check("structure", t!("Separación de los grupos"), Status::Violated, tf!("Silueta media de {}: no hay evidencia de grupos naturales.", num(s, 2))),
        None => check("structure", t!("Separación de los grupos"), Status::Warn, t!("Con menos de dos grupos no se puede medir la separación.")),
    };
    a.statistic = sil;
    out.assumptions.push(a);
    if !p.standardize && cols.len() > 1 {
        let ratio = global.iter().map(|g| g.1).fold(0.0, f64::max) / global.iter().map(|g| g.1).fold(f64::INFINITY, f64::min);
        if ratio > 5.0 {
            let mut a = check("scale", t!("Escalas comparables"), Status::Violated, t!("Las variables tienen escalas muy distintas y las de mayor magnitud dominan las distancias."));
            a.action = action(t!("Estandarizar variables"), "models.cluster", json!({ "standardize": true }));
            out.assumptions.push(a);
        }
    }
    if k > 1 && (smallest as f64) < 0.02 * n as f64 {
        out.assumptions.push(check("balance", t!("Grupos muy pequeños"), Status::Warn, tf!("El grupo más pequeño tiene {} filas; puede tratarse de valores atípicos.", smallest)));
    }
    out.interpretation.push(tf!("{} separa las {} filas en {} grupos{}.", title, n, k, sil.map_or(String::new(), |s| tf!(" con una silueta media de {}", num(s, 2)))));
    for (g, name) in names.iter().enumerate().take(6) {
        let mut o: Vec<usize> = (0..p.columns.len()).collect();
        o.sort_by(|a, b| profile[g][*b].abs().total_cmp(&profile[g][*a].abs()));
        let traits: Vec<String> = o
            .iter()
            .filter(|j| profile[g][**j].abs() >= 0.3)
            .take(2)
            .map(|j| format!("{} {}", p.columns[*j], if profile[g][*j] > 0.0 { t!("por encima de la media") } else { t!("por debajo de la media") }))
            .collect();
        out.interpretation.push(if traits.is_empty() { tf!("{}: valores cercanos a la media en todas las variables.", name) } else { format!("{name}: {}.", traits.join(" y ")) });
    }
    Ok(out)
}

/// Keeps the top of the tree readable: at most 60 leaves are drawn, and
/// smaller subtrees collapse into one leaf labelled with its size.
fn dendrogram(merges: &[stataxis_core::Merge], n: usize, cut: f64) -> Chart {
    const LEAVES: usize = 60;
    let (labels, shown) = if n <= LEAVES {
        ((1..=n).map(|i| i.to_string()).collect(), merges.to_vec())
    } else {
        let first = n - LEAVES;
        let mut id = std::collections::HashMap::new();
        let mut labels = Vec::new();
        let mut out = Vec::new();
        for (i, m) in merges.iter().enumerate().skip(first) {
            let mut map = |node: usize| {
                *id.entry(node).or_insert_with(|| {
                    let size = if node < n { 1 } else { merges[node - n].size };
                    labels.push(if size == 1 { (node + 1).to_string() } else { format!("({size})") });
                    labels.len() - 1
                })
            };
            let (left, right) = (map(m.left), map(m.right));
            out.push(stataxis_core::Merge { left, right, height: m.height, size: m.size });
            id.insert(n + i, LEAVES + i - first);
        }
        (labels, out)
    };
    Chart::new("dendrogram", t!("Dendrograma"), ChartData::Dendrogram { labels, merges: shown, cut }).labels("", t!("Distancia de fusión"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use stataxis_core::rng::{open_uniform, seeded_rng};
    use stataxis_stats::dist::norm_quantile;

    fn table(n: usize) -> Table {
        let mut r = seeded_rng(5, 0);
        let mut z = || norm_quantile(open_uniform(&mut r));
        let x1: Vec<f64> = (0..n).map(|_| z()).collect();
        let x2: Vec<f64> = (0..n).map(|_| z()).collect();
        let y: Vec<f64> = (0..n).map(|i| 5.0 + 2.0 * x1[i] - x2[i] + 0.5 * z()).collect();
        let het: Vec<f64> = (0..n).map(|i| 5.0 + 2.0 * x1[i] + x1[i].exp() * z()).collect();
        let b: Vec<Option<&str>> = (0..n).map(|i| Some(if x1[i] + 0.7 * z() > 0.0 { "sí" } else { "no" })).collect();
        let w: Vec<f64> = (0..n).map(|i| 1.0 + (i % 3) as f64).collect();
        let g: Vec<Option<&str>> = (0..n).map(|i| Some(["a", "b"][i % 2])).collect();
        let blob: Vec<f64> = (0..n).map(|i| 10.0 * (i % 3) as f64 + 0.3 * z()).collect();
        let blob2: Vec<f64> = (0..n).map(|i| -10.0 * (i % 3) as f64 + 0.3 * z()).collect();
        Table::new(vec![
            Column::numeric("y", y),
            Column::numeric("het", het),
            Column::numeric("x1", x1),
            Column::numeric("x2", x2),
            Column::numeric("w", w),
            Column::numeric("p", blob),
            Column::numeric("q", blob2),
            Column::text("b", &b),
            Column::text("g", &g),
        ])
    }

    fn reg(f: &str, method: RegressionMethod) -> RegressionParams {
        RegressionParams { formula: f.into(), method, weights: Some("w".into()), hc3: false, alpha: 0.05, l1_ratio: 0.5, folds: 5 }
    }

    #[test]
    fn linear_models() {
        let t = table(200);
        let c = RunContext::default();
        let r = regression(&t, &reg("y ~ x1 + x2 + C(g)", RegressionMethod::Ols), &c).unwrap();
        assert!(r.metric("r2").unwrap() > 0.9 && r.charts.iter().filter(|c| c.section == Section::Diagnostics).count() == 4);
        assert!(r.interpretation.iter().any(|s| s.contains("g[b]")));
        let h = regression(&t, &reg("het ~ x1", RegressionMethod::Ols), &c).unwrap();
        let a = h.assumptions.iter().find(|a| a.key == "homoscedasticity").unwrap();
        assert_eq!(a.action.as_ref().unwrap().params, json!({ "hc3": true }));
        assert_eq!(h.charts[0].id, "fit");
        for m in [RegressionMethod::Wls, RegressionMethod::Ridge, RegressionMethod::Lasso, RegressionMethod::ElasticNet] {
            assert!(regression(&t, &reg("y ~ x1 + x2", m), &c).unwrap().metric("r2").unwrap() > 0.9);
        }
    }

    #[test]
    fn logistic_with_text_response() {
        let t = table(300);
        let r = logistic(&t, &LogisticParams { formula: "b ~ x1 + x2".into(), l2: 0.0, threshold: 0.5, alpha: 0.05 }, &RunContext::default()).unwrap();
        assert!(r.metric("auc").unwrap() > 0.85);
        assert_eq!(r.payload["thresholds"].as_array().unwrap().len(), 101);
        assert_eq!(r.payload["positive"], "sí");
    }

    #[test]
    fn multivariate() {
        let t = table(150);
        let c = RunContext::default();
        let cols: Vec<String> = ["y", "x1", "x2", "p"].map(String::from).to_vec();
        let r = principal_components(&t, &PcaParams { columns: cols, standardize: true, group: Some("g".into()) }, &c).unwrap();
        assert!(r.metric("pc12").unwrap() > r.metric("pc1").unwrap() && r.charts[0].id == "biplot");
        for method in [ClusterMethod::Kmeans, ClusterMethod::Hierarchical, ClusterMethod::Dbscan] {
            let p = ClusterParams { columns: vec!["p".into(), "q".into()], method, k: 3, linkage: Linkage::Ward, eps: Some(0.5), min_points: 5, standardize: true };
            let r = clustering(&t, &p, &c).unwrap();
            assert_eq!(r.metric("clusters"), Some(3.0), "{method:?}");
            assert!(r.metric("silhouette").unwrap() > 0.8);
            if let Some(ChartData::Dendrogram { labels, merges, .. }) = r.charts.iter().find(|c| c.id == "dendrogram").map(|c| &c.data) {
                assert_eq!((labels.len(), merges.len()), (60, 59));
                assert!(merges.iter().enumerate().all(|(i, m)| m.left < 60 + i && m.right < 60 + i));
            }
        }
    }
}
