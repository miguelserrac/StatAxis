//! Econometric analyses: specification tests of a regression, Granger
//! causality, cointegration and vector autoregressions.

use crate::analysis::{action, check};
use crate::econometrics::{self as eco, Test};
use crate::formula::Formula;
use crate::ts_analysis::{future_axis, interpolate, join_x, line, stamp};
use crate::tsa;
use crate::vector::{johansen, Var, LARGEST, TRACE};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;
use stataxis_core::format::{auto, num, p_value, pct};
use stataxis_core::table::{epoch_ms, iso_date, ColumnData};
use stataxis_core::{
    t, tf, AnalysisResult, AssumptionCheck, AxisKind, Band, BarSeries, Cell, Chart, ChartData, LineSeries, Marker, Metric, Module, NumberFormat as Nf, PointSet, Result, ResultTable, RunContext,
    Section, StatError, Status, Table,
};
use stataxis_stats::descriptive::std_dev;
use stataxis_stats::dist::f_sf;
use stataxis_stats::normality::recommended;

fn axis_label(axis: AxisKind) -> &'static str {
    if axis == AxisKind::Time {
        t!("Fecha")
    } else {
        t!("Periodo")
    }
}

/// Adds the statistic and the p-value to a check.
fn with(mut c: AssumptionCheck, statistic: f64, p: f64) -> AssumptionCheck {
    c.statistic = Some(statistic).filter(|v| v.is_finite());
    c.p_value = Some(p).filter(|v| v.is_finite());
    c
}

// ------------------------------------------------------------ regression tests

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct RegressionTestsParams {
    /// Modelo, por ejemplo `y ~ x1 + x2`.
    pub formula: String,
    /// Columna de fecha u orden; vacía para usar el orden de las filas.
    #[serde(default)]
    pub time: Option<String>,
    /// Retardos del contraste de autocorrelación.
    #[serde(default)]
    pub lags: Option<usize>,
    /// Momento de la posible ruptura (primera observación de la segunda
    /// parte): una fecha, un valor de la columna de orden o una posición.
    #[serde(default)]
    pub break_at: Option<String>,
    /// Columna con dos grupos que se comparan con el contraste de Chow.
    #[serde(default)]
    pub group: Option<String>,
}

/// Date (`2020-03-01` or `01/03/2020`) or number typed by the user.
fn moment(text: &str, axis: AxisKind) -> Option<f64> {
    let text = text.trim();
    if axis == AxisKind::Value {
        return text.replace(',', ".").parse().ok();
    }
    let parts: Vec<i64> = text.split(['-', '/', '.']).map(|p| p.trim().parse().ok()).collect::<Option<_>>()?;
    let (y, m, d) = match parts[..] {
        [y, m, d] if y > 31 => (y, m, d),
        [d, m, y] if y > 31 => (y, m, d),
        [y, m] if y > 31 => (y, m, 1),
        [y] if y > 31 => (y, 1, 1),
        _ => return None,
    };
    ((1..=12).contains(&m) && (1..=31).contains(&d)).then(|| epoch_ms(y, m, d) as f64)
}

pub fn regression_tests(t: &Table, p: &RegressionTestsParams, _ctx: &RunContext) -> Result<AnalysisResult> {
    let d = Formula::parse(&p.formula)?.design(t)?;
    if !d.intercept {
        return Err(StatError::invalid(t!("Estos contrastes necesitan un modelo con constante.")));
    }
    let time = p.time.as_ref().filter(|c| !c.is_empty());
    let (at, axis): (Vec<Option<f64>>, AxisKind) = match time {
        None => (d.rows.iter().map(|r| Some(*r as f64 + 1.0)).collect(), AxisKind::Value),
        Some(c) => match &t.column(c)?.data {
            ColumnData::Datetime(v) => (d.rows.iter().map(|r| v[*r].map(|m| m as f64)).collect(), AxisKind::Time),
            ColumnData::Numeric(v) => (d.rows.iter().map(|r| Some(v[*r]).filter(|v| v.is_finite())).collect(), AxisKind::Value),
            ColumnData::Categorical { .. } => return Err(StatError::invalid(tf!("«{}» es texto; conviértela a fecha en la receta para usarla como eje temporal.", c))),
        },
    };
    let mut order: Vec<usize> = (0..d.n()).filter(|i| at[*i].is_some()).collect();
    order.sort_by(|a, b| at[*a].unwrap_or(0.0).total_cmp(&at[*b].unwrap_or(0.0)));
    let when: Vec<f64> = order.iter().filter_map(|i| at[*i]).collect();
    let d = d.keep(&order);
    let (n, k) = (d.n(), d.p());
    if n < k + 10 {
        return Err(StatError::insufficient(t!("los contrastes de la regresión"), k + 10, n));
    }
    let cols = eco::columns(&d.x);
    let y = &d.y;
    let e = eco::residuals(&cols, y)?;
    let fitted: Vec<f64> = y.iter().zip(&e).map(|(y, e)| y - e).collect();
    let lags = p.lags.unwrap_or(4.min(n / 10)).max(1);
    if lags > n / 4 {
        return Err(StatError::invalid(tf!("El número de retardos no puede pasar de {}.", n / 4)));
    }

    let mut table = ResultTable::new(
        "tests",
        t!("Contrastes de la regresión"),
        &[(t!("Contraste"), Nf::Auto), (t!("Hipótesis nula"), Nf::Auto), (t!("Estadístico"), Nf::Auto), (t!("gl"), Nf::Auto), (t!("Valor p"), Nf::PValue)],
    );
    let mut push = |name: &str, null: &str, r: &Test| {
        let df = r.df2.map_or(num(r.df, 0), |d2| format!("{}; {}", num(r.df, 0), num(d2, 0)));
        table.push(vec![name.into(), null.into(), r.statistic.into(), df.as_str().into(), r.p_value.into()]);
    };
    let mut out = AnalysisResult::new(Module::Models, tf!("Contrastes de la regresión · {}", d.response));
    out.subtitle = p.formula.trim().to_string();
    let word = |p: f64| if p < 0.001 { Status::Violated } else { Status::Warn };

    match eco::reset(&cols, y) {
        Ok(r) => {
            push(t!("RESET de Ramsey"), t!("La forma del modelo es correcta"), &r);
            let c = if r.p_value >= 0.05 {
                check("form", t!("Forma del modelo"), Status::Ok, tf!("RESET: {}. No se detectan curvas ni interacciones que falten.", p_value(r.p_value)))
            } else {
                check("form", t!("Forma del modelo"), word(r.p_value), tf!("RESET: {}. Falta alguna curva o interacción: prueba potencias, logaritmos o productos.", p_value(r.p_value)))
            };
            out.assumptions.push(with(c, r.statistic, r.p_value));
        }
        Err(_) => out.interpretation.push(t!("RESET no se puede calcular: todos los regresores son categorías.").into()),
    }
    match eco::white(&cols, &e) {
        Ok(r) => {
            push(t!("White"), t!("Varianza constante"), &r);
            let mut c = if r.p_value >= 0.05 {
                check("variance", t!("Varianza constante"), Status::Ok, tf!("White: {}. No hay indicios de varianza desigual.", p_value(r.p_value)))
            } else {
                check("variance", t!("Varianza constante"), word(r.p_value), tf!("White: {}. La varianza de los errores cambia: los errores estándar habituales no son fiables.", p_value(r.p_value)))
            };
            if r.p_value < 0.05 {
                c.action = action(t!("Usar errores robustos HC3"), "models.regression", json!({ "formula": p.formula, "method": "ols", "hc3": true }));
            }
            out.assumptions.push(with(c, r.statistic, r.p_value));
        }
        Err(e) => out.interpretation.push(e.to_string()),
    }
    let bg = eco::breusch_godfrey(&cols, &e, lags)?;
    push(&tf!("Breusch-Godfrey (hasta el retardo {})", lags), t!("Errores sin autocorrelación"), &bg);
    let c = if bg.p_value >= 0.05 {
        check("autocorrelation", t!("Errores sin autocorrelación"), Status::Ok, tf!("Breusch-Godfrey: {}. Los errores no dependen de los anteriores.", p_value(bg.p_value)))
    } else {
        check("autocorrelation", t!("Errores sin autocorrelación"), word(bg.p_value), tf!("Breusch-Godfrey: {}. Cada error se parece a los anteriores: añade retardos o usa ARIMA con regresores.", p_value(bg.p_value)))
    };
    out.assumptions.push(with(c, bg.statistic, bg.p_value));

    let (path, top, cusum_p) = eco::cusum(&e, k);
    table_row(&mut table, t!("CUSUM"), t!("Coeficientes estables"), top, cusum_p);
    let c = if cusum_p >= 0.05 {
        check("stability", t!("Coeficientes estables"), Status::Ok, tf!("CUSUM: {}. No se detectan cambios a lo largo de los datos.", p_value(cusum_p)))
    } else {
        check("stability", t!("Coeficientes estables"), word(cusum_p), tf!("CUSUM: {}. La relación cambia a lo largo de los datos.", p_value(cusum_p)))
    };
    out.assumptions.push(with(c, top, cusum_p));

    // Chow with the break or the groups given by the user.
    let group = p.group.as_ref().filter(|g| !g.is_empty());
    let mut chow_push = |name: &str, r: &Test, detail: &str| {
        let df = format!("{}; {}", num(r.df, 0), num(r.df2.unwrap_or(f64::NAN), 0));
        table.push(vec![name.into(), t!("Mismos coeficientes en las dos partes").into(), r.statistic.into(), df.as_str().into(), r.p_value.into()]);
        out.interpretation.push(if r.p_value < 0.05 {
            tf!("Chow: los coeficientes son distintos {} ({}); conviene un modelo para cada parte.", detail, p_value(r.p_value))
        } else {
            tf!("Chow: no hay pruebas de que los coeficientes sean distintos {} ({}).", detail, p_value(r.p_value))
        });
        out.metrics.push(Metric::new("chow_p", t!("Valor p de Chow"), r.p_value).format(Nf::PValue));
    };
    let mut cut = None;
    if let Some(text) = p.break_at.as_ref().filter(|s| !s.trim().is_empty()) {
        let v = moment(text, axis).ok_or_else(|| StatError::invalid(tf!("No se entiende «{}» como momento de la ruptura.", text.trim())))?;
        let b = when.partition_point(|w| *w < v);
        if b <= k || n - b <= k {
            return Err(StatError::invalid(tf!("La ruptura deja {} observaciones antes y {} después; cada parte necesita más de {}.", b, n - b, k)));
        }
        let r = eco::chow(&cols, y, &(0..n).map(|i| i >= b).collect::<Vec<_>>())?;
        let label = shown(when[b], axis);
        chow_push(&tf!("Chow (ruptura en {})", label), &r, &tf!("antes y después de {}", label));
        cut = Some(when[b]);
    } else if let Some(g) = group {
        let v = t.factor(g)?;
        let codes: Vec<usize> = d.rows.iter().map(|r| v.codes[*r]).collect::<Option<_>>().ok_or_else(|| StatError::invalid(tf!("«{}» tiene celdas vacías en las filas del modelo.", g)))?;
        let mut seen = codes.clone();
        seen.sort_unstable();
        seen.dedup();
        let names: Vec<String> = seen.iter().map(|c| v.levels[*c].clone()).collect();
        let second: Vec<bool> = codes.iter().map(|c| *c != seen[0]).collect();
        if names.len() != 2 {
            return Err(StatError::invalid(tf!("«{}» debe tener exactamente dos grupos.", g)));
        }
        let r = eco::chow(&cols, y, &second)?;
        chow_push(&tf!("Chow (grupos de {})", g), &r, &tf!("en {} y {}", names[0], names[1]));
    }
    let failed = out.assumptions.iter().filter(|a| a.status != Status::Ok).count();
    out.metrics.insert(0, Metric::new("n", t!("Observaciones"), n).format(Nf::Integer));
    out.metrics.insert(1, Metric::new("failed", t!("Problemas detectados"), failed).format(Nf::Integer));
    out.metrics.insert(2, Metric::new("rmse", t!("Error est. residual"), (e.iter().map(|v| v * v).sum::<f64>() / (n - k) as f64).sqrt()));
    out.metrics.insert(3, Metric::new("dw", "Durbin-Watson", e.windows(2).map(|w| (w[1] - w[0]).powi(2)).sum::<f64>() / e.iter().map(|v| v * v).sum::<f64>()));
    if let Ok((name, r)) = recommended(&e) {
        table_row(&mut table, name, t!("Errores normales"), r.statistic, r.p_value);
        let c = if r.p_value >= 0.05 {
            check("normality", t!("Normalidad de los residuos"), Status::Ok, tf!("{}: {}.", name, p_value(r.p_value)))
        } else {
            check("normality", t!("Normalidad de los residuos"), Status::Warn, tf!("{}: {}. Con muestras grandes apenas afecta a los contrastes.", name, p_value(r.p_value)))
        };
        out.assumptions.push(with(c, r.statistic, r.p_value));
    }
    out.tables.push(table);

    // Charts: possible breaks, stability and residuals.
    let breaks = eco::breaks(&cols, y);
    let best = breaks.iter().copied().max_by(|a, b| a.1.total_cmp(&b.1));
    let bounds = [1.36, -1.36];
    out.charts.push(
        line(
            "cusum",
            t!("Estabilidad de los coeficientes (CUSUM)"),
            axis,
            vec![LineSeries::new(t!("Suma acumulada de los residuos"), &when, &path)],
            vec![Band::new("95 %", &when, &vec![bounds[1]; n], &vec![bounds[0]; n])],
            vec![],
            cut.map(|c| Marker::x(c, t!("Ruptura indicada"))).into_iter().collect(),
        )
        .labels(axis_label(axis), t!("Suma tipificada")),
    );
    if let Some((b, f)) = best {
        let x: Vec<f64> = breaks.iter().map(|b| when[b.0]).collect();
        let v: Vec<f64> = breaks.iter().map(|b| b.1).collect();
        out.charts.push(
            line("breaks", t!("Contraste de Chow en cada posible ruptura"), axis, vec![LineSeries::new(t!("F de Chow"), &x, &v)], vec![], vec![], vec![Marker::x(when[b], &tf!("Máximo: {}", shown(when[b], axis)))]).labels(axis_label(axis), "F"),
        );
        if cusum_p < 0.05 {
            out.interpretation.push(tf!("El cambio más claro está en {} (F = {}). Su valor p no se puede leer como el de una fecha elegida de antemano.", shown(when[b], axis), auto(f)));
        }
    }
    out.charts.push(
        Chart::new("residuals", t!("Residuos y valores ajustados"), ChartData::Scatter { points: vec![PointSet::new(t!("Residuos"), &fitted, &e)], lines: vec![], bands: vec![], markers: vec![Marker::y(0.0, "")], vectors: vec![] })
            .labels(t!("Valor ajustado"), t!("Residuo")),
    );
    out.charts.push(line("residuals_time", t!("Residuos en orden"), axis, vec![LineSeries::new(t!("Residuo"), &when, &e)], vec![], vec![], vec![Marker::y(0.0, "")]).labels(axis_label(axis), t!("Residuo")));
    out.interpretation.insert(
        0,
        if failed == 0 {
            t!("La regresión supera todos los contrastes: sus errores estándar y valores p son fiables.").to_string()
        } else {
            tf!("Contrastes con problemas: {}.", out.assumptions.iter().filter(|a| a.status != Status::Ok).map(|a| a.name.clone()).collect::<Vec<_>>().join(", "))
        },
    );
    if time.is_none() {
        out.interpretation.push(t!("Sin columna de tiempo se usa el orden de las filas: la autocorrelación y la estabilidad solo tienen sentido si ese orden importa.").into());
    }
    out.payload = json!({ "failed": failed, "break": best.map(|b| shown(when[b.0], axis)), "break_f": best.map(|b| b.1) });
    Ok(out)
}

fn table_row(table: &mut ResultTable, name: &str, null: &str, statistic: f64, p: f64) {
    table.push(vec![name.into(), null.into(), statistic.into(), Cell::Null, p.into()]);
}

fn shown(x: f64, axis: AxisKind) -> String {
    match axis {
        AxisKind::Time => iso_date(x as i64),
        AxisKind::Value => auto(x),
    }
}

// ------------------------------------------------------------ several series

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Change {
    /// Las series tal como están.
    #[default]
    None,
    /// Diferencia con el periodo anterior.
    Diff,
    /// Diferencia de logaritmos: crecimiento relativo.
    LogDiff,
}

struct Several {
    x: Vec<f64>,
    /// Series as given.
    level: Vec<Vec<f64>>,
    /// Series used in the model.
    y: Vec<Vec<f64>>,
    axis: AxisKind,
    notes: Vec<String>,
}

fn several(t: &Table, time: Option<&String>, names: &[String], change: Change, log: bool) -> Result<Several> {
    if (1..names.len()).any(|i| names[..i].contains(&names[i])) {
        return Err(StatError::invalid(t!("Hay una serie repetida.")));
    }
    let cols: Vec<&[f64]> = names.iter().map(|c| t.numeric(c)).collect::<Result<_>>()?;
    let n = cols.first().map_or(0, |c| c.len());
    let (key, axis): (Vec<Option<f64>>, AxisKind) = match time.filter(|t| !t.is_empty()) {
        None => ((0..n).map(|i| Some(i as f64 + 1.0)).collect(), AxisKind::Value),
        Some(c) => match &t.column(c)?.data {
            ColumnData::Datetime(v) => (v.iter().map(|m| m.map(|m| m as f64)).collect(), AxisKind::Time),
            ColumnData::Numeric(v) => (v.iter().map(|x| Some(*x).filter(|x| x.is_finite())).collect(), AxisKind::Value),
            ColumnData::Categorical { .. } => return Err(StatError::invalid(tf!("«{}» es texto; conviértela a fecha en la receta para usarla como eje temporal.", c))),
        },
    };
    let mut rows: Vec<(f64, usize)> = key.iter().enumerate().filter_map(|(i, k)| k.map(|k| (k, i))).collect();
    let mut notes = Vec::new();
    if rows.len() < n {
        notes.push(tf!("Se han omitido {} filas sin fecha.", n - rows.len()));
    }
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    if rows.windows(2).any(|w| w[0].0 == w[1].0) {
        return Err(StatError::invalid(t!("Hay varias filas con la misma fecha: resume antes la tabla con una tabla dinámica.")));
    }
    // Only the stretch where every series has started and none has ended.
    let known = |i: &(f64, usize)| cols.iter().all(|c| c[i.1].is_finite());
    let (Some(a), Some(b)) = (rows.iter().position(known), rows.iter().rposition(known)) else {
        return Err(StatError::insufficient(t!("el análisis conjunto de las series"), 20, 0));
    };
    let rows = &rows[a..=b];
    let mut level: Vec<Vec<f64>> = cols.iter().map(|c| rows.iter().map(|r| c[r.1]).collect()).collect();
    let gaps = level.iter().flatten().filter(|v| v.is_nan()).count();
    if gaps > 0 {
        notes.push(tf!("Valores ausentes interpolados linealmente: {}.", gaps));
        level.iter_mut().for_each(|s| interpolate(s));
    }
    if level[0].len() < 20 {
        return Err(StatError::insufficient(t!("el análisis conjunto de las series"), 20, level[0].len()));
    }
    for (s, name) in level.iter().zip(names) {
        if s.iter().all(|v| *v == s[0]) {
            return Err(StatError::invalid(tf!("«{}» es constante.", name)));
        }
        if (log || change == Change::LogDiff) && s.iter().any(|v| *v <= 0.0) {
            return Err(StatError::invalid(tf!("«{}» tiene valores que no son positivos: no admite logaritmos.", name)));
        }
    }
    let x: Vec<f64> = rows.iter().map(|r| r.0).collect();
    let step = |s: &Vec<f64>, f: fn(f64) -> f64| s.windows(2).map(|w| f(w[1]) - f(w[0])).collect::<Vec<f64>>();
    let (x, y) = match change {
        Change::None if log => (x, level.iter().map(|s| s.iter().map(|v| v.ln()).collect()).collect()),
        Change::None => (x, level.clone()),
        Change::Diff => (x[1..].to_vec(), level.iter().map(|s| step(s, |v| v)).collect()),
        Change::LogDiff => (x[1..].to_vec(), level.iter().map(|s| step(s, f64::ln)).collect()),
    };
    Ok(Several { x, level, y, axis, notes })
}

fn change_label(c: Change) -> &'static str {
    match c {
        Change::None => t!("sin transformar"),
        Change::Diff => t!("en diferencias"),
        Change::LogDiff => t!("en crecimiento relativo (diferencia de logaritmos)"),
    }
}

struct Choice {
    lags: usize,
    table: Option<ResultTable>,
}

/// Number of lags given by the user or with the least AIC, always with the
/// same rows for every candidate.
fn choose_lags(y: &[Vec<f64>], given: Option<usize>) -> Result<Choice> {
    let (k, n) = (y.len(), y[0].len());
    // At least three rows for each coefficient of an equation.
    let most = (((n as f64 / 3.0 - 1.0) / k as f64) as usize).clamp(1, 24);
    if let Some(l) = given {
        if l == 0 || l > most {
            return Err(StatError::invalid(tf!("Con estos datos el número de retardos debe estar entre 1 y {}.", most)));
        }
        return Ok(Choice { lags: l, table: None });
    }
    let most = most.min(12);
    let mut table = ResultTable::new("order", t!("Elección del número de retardos"), &[(t!("Retardos"), Nf::Integer), ("AIC", Nf::Auto), ("BIC", Nf::Auto), (t!("Hannan-Quinn"), Nf::Auto)]).section(Section::Validation);
    let mut best = (1, f64::INFINITY);
    for l in 1..=most {
        let m = Var::fit(y, l, most)?;
        table.push(vec![l.into(), m.aic.into(), m.bic.into(), m.hqic.into()]);
        if m.aic < best.1 {
            best = (l, m.aic);
        }
    }
    table.strong.push(best.0 - 1);
    Ok(Choice { lags: best.0, table: Some(table) })
}

/// Unit root test of every series, with the way out when some is not
/// stationary.
fn stationary(out: &mut AnalysisResult, s: &Several, names: &[String], change: Change, kind: &str, params: serde_json::Value) -> Result<()> {
    let mut table = ResultTable::new("stationarity", t!("Raíz unitaria (Dickey-Fuller aumentado)"), &[(t!("Serie"), Nf::Auto), (t!("Estadístico"), Nf::Auto), (t!("Retardos"), Nf::Integer), (t!("Valor p"), Nf::PValue)]).section(Section::Diagnostics);
    let mut walking = Vec::new();
    for (v, name) in s.y.iter().zip(names) {
        let r = tsa::adf(v, false)?;
        table.push(vec![name.as_str().into(), r.statistic.into(), r.lags.into(), r.p_value.into()]);
        if r.p_value >= 0.05 {
            walking.push(name.clone());
        }
    }
    out.tables.push(table);
    let mut c = if walking.is_empty() {
        check("stationarity", t!("Series estacionarias"), Status::Ok, t!("Dickey-Fuller descarta la raíz unitaria en todas las series."))
    } else {
        check("stationarity", t!("Series estacionarias"), Status::Violated, tf!("Podrían tener raíz unitaria: {}. Con series así las relaciones pueden ser espurias; usa diferencias.", walking.join(", ")))
    };
    if !walking.is_empty() && change == Change::None {
        let positive = s.level.iter().flatten().all(|v| *v > 0.0);
        let mut params = params;
        params["change"] = json!(if positive { "log_diff" } else { "diff" });
        params["lags"] = json!(null);
        c.action = action(if positive { t!("Usar crecimientos") } else { t!("Usar diferencias") }, kind, params);
    }
    out.assumptions.push(c);
    Ok(())
}

// ------------------------------------------------------------------- granger

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct GrangerParams {
    /// Columna de fecha u orden; vacía para usar el orden de las filas.
    #[serde(default)]
    pub time: Option<String>,
    /// Entre 2 y 8 series.
    pub columns: Vec<String>,
    /// Transformación previa de las series.
    #[serde(default)]
    pub change: Change,
    /// Retardos; vacío para elegirlos por AIC.
    #[serde(default)]
    pub lags: Option<usize>,
}

pub fn granger(t: &Table, p: &GrangerParams, ctx: &RunContext) -> Result<AnalysisResult> {
    let k = p.columns.len();
    if !(2..=8).contains(&k) {
        return Err(StatError::invalid(t!("Elige entre 2 y 8 series.")));
    }
    let s = several(t, p.time.as_ref(), &p.columns, p.change, false)?;
    let n = s.y[0].len();
    let choice = choose_lags(&s.y, p.lags)?;
    let lags = choice.lags;
    let test = |cause: usize, effect: usize, l: usize| -> Result<(f64, f64, f64)> {
        let m = Var::fit(&[s.y[effect].clone(), s.y[cause].clone()], l, 0)?;
        let f = m.causality(1, 0)?.0;
        Ok((f, m.df_residual(), f_sf(f, l as f64, m.df_residual())))
    };
    let mut out = AnalysisResult::new(Module::Models, t!("Causalidad de Granger"));
    out.subtitle = tf!("Retardos: {}; series {}", lags, change_label(p.change));
    let mut table = ResultTable::new("granger", t!("¿Ayuda el pasado de una serie a predecir otra?"), &[(t!("Causa"), Nf::Auto), (t!("Efecto"), Nf::Auto), ("F", Nf::Auto), (t!("gl"), Nf::Auto), (t!("Valor p"), Nf::PValue), (t!("Conclusión"), Nf::Auto)]);
    let mut grid = vec![vec![f64::NAN; k]; k];
    let mut found: Vec<(usize, usize, f64)> = Vec::new();
    for cause in 0..k {
        ctx.check()?;
        for effect in (0..k).filter(|e| *e != cause) {
            let (f, d2, pv) = test(cause, effect, lags)?;
            grid[cause][effect] = 1.0 - pv;
            table.push(vec![p.columns[cause].as_str().into(), p.columns[effect].as_str().into(), f.into(), format!("{}; {}", lags, num(d2, 0)).as_str().into(), pv.into(), if pv < 0.05 { t!("Ayuda a predecir") } else { t!("Sin pruebas") }.into()]);
            if pv < 0.05 {
                found.push((cause, effect, pv));
            }
        }
    }
    out.metrics = vec![
        Metric::new("found", t!("Relaciones detectadas"), found.len()).format(Nf::Integer),
        Metric::new("lags", t!("Retardos"), lags).format(Nf::Integer),
        Metric::new("n", t!("Observaciones"), n).format(Nf::Integer),
    ];
    out.tables.push(table);
    out.charts.push(line_of(&s, &p.columns, p.change));
    out.charts.push(Chart::new("grid", t!("Evidencia de cada relación, 1 − p (fila: causa; columna: efecto)"), ChartData::Heatmap { x: p.columns.clone(), y: p.columns.clone(), values: grid, min: 0.0, max: 1.0 }).labels(t!("Efecto"), t!("Causa")));
    // Does the conclusion depend on the number of lags?
    let most = (((n as f64 / 3.0 - 1.0) / 2.0) as usize).clamp(1, 12).max(lags);
    let xs: Vec<f64> = (1..=most).map(|l| l as f64).collect();
    if k <= 3 && most > 1 {
        let mut series = Vec::new();
        for cause in 0..k {
            for effect in (0..k).filter(|e| *e != cause) {
                let v: Vec<f64> = (1..=most).map(|l| test(cause, effect, l).map(|r| r.2)).collect::<Result<_>>()?;
                series.push(LineSeries::new(&format!("{} → {}", p.columns[cause], p.columns[effect]), &xs, &v));
            }
        }
        out.charts.push(
            Chart::new("lags", t!("Valor p según el número de retardos"), ChartData::Line { series, bands: vec![], points: vec![], markers: vec![Marker::y(0.05, "0,05"), Marker::x(lags as f64, t!("Usados"))], x_axis: AxisKind::Value })
                .labels(t!("Retardos"), t!("Valor p"))
                .section(Section::Validation),
        );
    }
    let params = json!({ "time": p.time, "columns": p.columns, "change": p.change, "lags": p.lags });
    stationary(&mut out, &s, &p.columns, p.change, "models.granger", params)?;
    out.tables.extend(choice.table);
    for (cause, effect, pv) in &found {
        let both = found.iter().any(|(a, b, _)| a == effect && b == cause);
        if both && cause > effect {
            continue;
        }
        out.interpretation.push(if both {
            tf!("{} y {} se ayudan a predecir mutuamente.", p.columns[*cause], p.columns[*effect])
        } else {
            tf!("El pasado de {} ayuda a predecir {} ({}).", p.columns[*cause], p.columns[*effect], p_value(*pv))
        });
    }
    if found.is_empty() {
        out.interpretation.push(t!("Ninguna serie mejora la predicción de otra más allá de su propio pasado.").into());
    }
    out.interpretation.push(t!("Causalidad de Granger significa capacidad de predecir, no una relación de causa y efecto.").into());
    out.interpretation.extend(s.notes);
    out.payload = json!({ "lags": lags, "found": found.iter().map(|(a, b, p_value)| json!({ "cause": p.columns[*a], "effect": p.columns[*b], "p_value": p_value })).collect::<Vec<_>>() });
    Ok(out)
}

/// The series of the model, standardised when they have different scales.
fn line_of(s: &Several, names: &[String], change: Change) -> Chart {
    let sd: Vec<f64> = s.y.iter().map(|v| std_dev(v)).collect();
    let (lo, hi) = sd.iter().fold((f64::INFINITY, 0.0f64), |(a, b), v| (a.min(*v), b.max(*v)));
    let wide = hi > 5.0 * lo;
    let series = s
        .y
        .iter()
        .zip(names)
        .zip(&sd)
        .map(|((v, name), sd)| {
            if !wide {
                return LineSeries::new(name, &s.x, v);
            }
            let m = v.iter().sum::<f64>() / v.len() as f64;
            LineSeries::new(name, &s.x, &v.iter().map(|x| (x - m) / sd).collect::<Vec<_>>())
        })
        .collect();
    let title = match (change, wide) {
        (Change::None, false) => t!("Series"),
        (Change::None, true) => t!("Series tipificadas"),
        (_, false) => t!("Series transformadas"),
        (_, true) => t!("Series transformadas y tipificadas"),
    };
    line("series", title, s.axis, series, vec![], vec![], vec![])
}

// ------------------------------------------------------------- cointegration

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct CointegrationParams {
    /// Columna de fecha u orden; vacía para usar el orden de las filas.
    #[serde(default)]
    pub time: Option<String>,
    /// Entre 2 y 6 series; la primera es la que se explica a largo plazo.
    pub columns: Vec<String>,
    /// Usar logaritmos: los coeficientes son elasticidades.
    #[serde(default)]
    pub log: bool,
    /// Retardos de las diferencias en Johansen; vacío para elegirlos por AIC.
    #[serde(default)]
    pub lags: Option<usize>,
}

pub fn cointegration(t: &Table, p: &CointegrationParams, _ctx: &RunContext) -> Result<AnalysisResult> {
    let k = p.columns.len();
    if !(2..=6).contains(&k) {
        return Err(StatError::invalid(t!("Elige entre 2 y 6 series.")));
    }
    let s = several(t, p.time.as_ref(), &p.columns, Change::None, p.log)?;
    let n = s.y[0].len();
    // A model with `l + 1` lags in levels has `l` in differences.
    let choice = choose_lags(&s.y, p.lags.map(|l| l + 1))?;
    let lags = choice.lags - 1;
    let label = |name: &String| if p.log { format!("ln({name})") } else { name.clone() };
    let names: Vec<String> = p.columns.iter().map(label).collect();

    let mut cols = vec![vec![1.0; n]];
    cols.extend(s.y[1..].iter().cloned());
    let x = stataxis_stats::linalg::from_columns(&cols);
    let (b, _) = stataxis_stats::linalg::least_squares(x.as_ref(), &s.y[0], t!("la relación de largo plazo"))?;
    let gap = eco::residuals(&cols, &s.y[0])?;
    let eg = tsa::engle_granger(&gap, k)?;
    let j = johansen(&s.y, lags)?;
    let rank = (0..k).take_while(|r| j.trace[*r] > TRACE[k - 1 - r][1]).count();
    let rank_max = (0..k).take_while(|r| j.largest[*r] > LARGEST[k - 1 - r][1]).count();

    let mut out = AnalysisResult::new(Module::Models, tf!("Cointegración · {}", p.columns.join(", ")));
    out.subtitle = if p.log { t!("Series en logaritmos").into() } else { String::new() };
    let mut equation = format!("{} = {}", names[0], auto(b[0]));
    for (c, name) in b[1..].iter().zip(&names[1..]) {
        equation.push_str(&format!(" {} {}·{}", if *c < 0.0 { "-" } else { "+" }, auto(c.abs()), name));
    }
    out.equation = equation;
    out.metrics = vec![
        Metric::new("eg_p", t!("Valor p (Engle-Granger)"), eg.p_value).format(Nf::PValue),
        Metric::new("rank", t!("Relaciones (Johansen)"), rank).format(Nf::Integer),
        Metric::new("n", t!("Observaciones"), n).format(Nf::Integer),
    ];
    let mut table = ResultTable::new("engle_granger", t!("Engle-Granger: raíz unitaria en la desviación"), &[(t!("Estadístico"), Nf::Auto), (t!("Retardos"), Nf::Integer), (t!("Valor p"), Nf::PValue), (t!("Crítico 1 %"), Nf::Auto), (t!("Crítico 5 %"), Nf::Auto), (t!("Crítico 10 %"), Nf::Auto)]);
    table.push(vec![eg.statistic.into(), eg.lags.into(), eg.p_value.into(), eg.critical[0].into(), eg.critical[1].into(), eg.critical[2].into()]);
    out.tables.push(table);
    let mut table = ResultTable::new(
        "johansen",
        t!("Johansen: número de relaciones de largo plazo"),
        &[(t!("Hipótesis nula"), Nf::Auto), (t!("Autovalor"), Nf::Auto), (t!("Traza"), Nf::Auto), (t!("Crítico 5 %"), Nf::Auto), (t!("Autovalor máximo"), Nf::Auto), (t!("Crítico 5 %"), Nf::Auto), (t!("Conclusión"), Nf::Auto)],
    );
    for r in 0..k {
        let null = if r == 0 { t!("Ninguna relación").to_string() } else { tf!("Como mucho {}", r) };
        table.push(vec![null.as_str().into(), j.eigenvalues[r].into(), j.trace[r].into(), TRACE[k - 1 - r][1].into(), j.largest[r].into(), LARGEST[k - 1 - r][1].into(), if j.trace[r] > TRACE[k - 1 - r][1] { t!("Se rechaza") } else { t!("No se rechaza") }.into()]);
    }
    out.tables.push(table);
    if rank > 0 && rank < k {
        let heads: Vec<String> = (1..=rank).flat_map(|r| [tf!("Relación {}", r), tf!("Velocidad de ajuste {}", r)]).collect();
        let mut spec = vec![(t!("Serie"), Nf::Auto)];
        spec.extend(heads.iter().map(|h| (h.as_str(), Nf::Auto)));
        let mut table = ResultTable::new("vectors", t!("Relaciones de Johansen (la primera serie con peso 1)"), &spec);
        for (i, name) in names.iter().enumerate() {
            let mut row: Vec<Cell> = vec![name.as_str().into()];
            (0..rank).for_each(|r| row.extend([Cell::from(j.vectors[(i, r)]), j.adjustment[(i, r)].into()]));
            table.push(row);
        }
        out.tables.push(table);
    }
    // Error correction: how much of the gap closes in a period.
    let d = |v: &[f64]| v.windows(2).map(|w| w[1] - w[0]).collect::<Vec<f64>>();
    let mut cols = vec![vec![1.0; n - 1], gap[..n - 1].to_vec()];
    cols.extend(s.y[1..].iter().map(|v| d(v)));
    let x = stataxis_stats::linalg::from_columns(&cols);
    let target = d(&s.y[0]);
    let (c, inv) = stataxis_stats::linalg::least_squares(x.as_ref(), &target, t!("el modelo de corrección del error"))?;
    let e = eco::residuals(&cols, &target)?;
    let df = (n - 1 - cols.len()) as f64;
    let s2 = e.iter().map(|v| v * v).sum::<f64>() / df;
    let mut table = ResultTable::new("correction", t!("Corrección del error a corto plazo"), &[(t!("Término"), Nf::Auto), (t!("Estimación"), Nf::Auto), (t!("Error est."), Nf::Auto), ("t", Nf::Auto), (t!("Valor p"), Nf::PValue)]);
    let mut terms = vec![t!("(Constante)").to_string(), t!("Desviación del periodo anterior").to_string()];
    terms.extend(names[1..].iter().map(|n| format!("Δ {n}")));
    for (i, name) in terms.iter().enumerate() {
        let se = (s2 * inv[(i, i)]).sqrt();
        table.push(vec![name.as_str().into(), c[i].into(), se.into(), (c[i] / se).into(), stataxis_stats::dist::t_two_sided(c[i] / se, df).into()]);
    }
    out.tables.push(table);

    let fitted: Vec<f64> = s.y[0].iter().zip(&gap).map(|(y, e)| y - e).collect();
    out.charts.push(line("long_run", t!("Relación de largo plazo"), s.axis, vec![LineSeries::new(&names[0], &s.x, &s.y[0]), LineSeries::new(t!("Equilibrio según las demás"), &s.x, &fitted).dashed()], vec![], vec![], vec![]).labels(axis_label(s.axis), &names[0]));
    let sd = std_dev(&gap);
    out.charts.push(
        line("gap", t!("Desviación del equilibrio"), s.axis, vec![LineSeries::new(t!("Desviación"), &s.x, &gap)], vec![Band::new(t!("Dos desviaciones típicas"), &s.x, &vec![-2.0 * sd; n], &vec![2.0 * sd; n])], vec![], vec![Marker::y(0.0, "")])
            .labels(axis_label(s.axis), t!("Desviación")),
    );

    // The tests only make sense with series that wander.
    let mut roots = ResultTable::new("stationarity", t!("Raíz unitaria (Dickey-Fuller aumentado)"), &[(t!("Serie"), Nf::Auto), (t!("p en niveles"), Nf::PValue), (t!("p en diferencias"), Nf::PValue)]).section(Section::Diagnostics);
    let (mut still, mut twice) = (Vec::new(), Vec::new());
    for (v, name) in s.y.iter().zip(&names) {
        let (a, b) = (tsa::adf(v, false)?.p_value, tsa::adf(&d(v), false)?.p_value);
        roots.push(vec![name.as_str().into(), a.into(), b.into()]);
        if a < 0.05 {
            still.push(name.clone());
        }
        if b >= 0.05 {
            twice.push(name.clone());
        }
    }
    out.tables.push(roots);
    out.assumptions.push(if still.is_empty() && twice.is_empty() {
        check("order", t!("Series integradas de orden 1"), Status::Ok, t!("Todas tienen raíz unitaria en niveles y no en diferencias."))
    } else if twice.is_empty() {
        check("order", t!("Series integradas de orden 1"), Status::Warn, tf!("Ya son estacionarias: {}. La cointegración se busca entre series que no lo son.", still.join(", ")))
    } else {
        check("order", t!("Series integradas de orden 1"), Status::Warn, tf!("Siguen con raíz unitaria al diferenciarlas: {}.", twice.join(", ")))
    });
    let agree = (eg.p_value < 0.05) == (rank > 0);
    out.assumptions.push(check(
        "agreement",
        t!("Acuerdo entre contrastes"),
        if agree && rank == rank_max { Status::Ok } else { Status::Warn },
        if !agree {
            t!("Engle-Granger y Johansen no coinciden: la evidencia es débil.").to_string()
        } else if rank != rank_max {
            tf!("La traza indica {} y el autovalor máximo {}: el número de relaciones es dudoso.", rank, rank_max)
        } else {
            t!("Engle-Granger y Johansen llegan a la misma conclusión.").to_string()
        },
    ));
    out.assumptions.push(check(
        "size",
        t!("Longitud de las series"),
        if n >= 50 { Status::Ok } else { Status::Warn },
        if n >= 50 { tf!("{} observaciones.", n) } else { tf!("{} observaciones: con menos de 50 estos contrastes detectan poco.", n) },
    ));
    out.tables.extend(choice.table);

    out.interpretation.push(if eg.p_value < 0.05 {
        tf!("Las series están cointegradas ({}): aunque cada una vague por su cuenta, se mantienen unidas a largo plazo.", p_value(eg.p_value))
    } else {
        tf!("Engle-Granger no detecta cointegración ({}).", p_value(eg.p_value))
    });
    out.interpretation.push(match rank {
        0 => t!("Johansen no encuentra ninguna relación de largo plazo.").to_string(),
        r if r == k => t!("Johansen rechaza todas las hipótesis: las series parecen estacionarias y no hace falta cointegración.").to_string(),
        1 => t!("Johansen encuentra una relación de largo plazo.").to_string(),
        r => tf!("Johansen encuentra {} relaciones de largo plazo.", r),
    });
    let related = eg.p_value < 0.05 || rank > 0;
    if related && c[1] < 0.0 && c[1] > -1.0 {
        out.interpretation.push(tf!("Cada periodo se corrige un {} de la desviación; la mitad desaparece en {} periodos.", pct(-c[1], 0), num(0.5f64.ln() / (1.0 + c[1]).ln(), 1)));
    }
    if !related {
        out.interpretation.push(t!("Una regresión entre estas series en niveles puede ser espuria: trabaja con diferencias.").into());
    }
    out.interpretation.extend(s.notes);
    out.payload = json!({ "p_value": eg.p_value, "rank": rank, "coefficients": b, "adjustment": c[1] });
    Ok(out)
}

// ----------------------------------------------------------------------- var

fn default_horizon() -> usize {
    12
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct VarParams {
    /// Columna de fecha u orden; vacía para usar el orden de las filas.
    #[serde(default)]
    pub time: Option<String>,
    /// Entre 2 y 6 series, de la que reacciona más despacio a la más rápida.
    pub columns: Vec<String>,
    /// Transformación previa de las series.
    #[serde(default)]
    pub change: Change,
    /// Retardos; vacío para elegirlos por AIC.
    #[serde(default)]
    pub lags: Option<usize>,
    /// Periodos de la previsión y de las respuestas.
    #[serde(default = "default_horizon")]
    pub horizon: usize,
}

pub fn vector_autoregression(t: &Table, p: &VarParams, ctx: &RunContext) -> Result<AnalysisResult> {
    let k = p.columns.len();
    if !(2..=6).contains(&k) {
        return Err(StatError::invalid(t!("Elige entre 2 y 6 series.")));
    }
    let h = p.horizon;
    if !(1..=60).contains(&h) {
        return Err(StatError::invalid(t!("El horizonte debe estar entre 1 y 60 periodos.")));
    }
    let s = several(t, p.time.as_ref(), &p.columns, p.change, false)?;
    let choice = choose_lags(&s.y, p.lags)?;
    let m = Var::fit(&s.y, choice.lags, 0)?;
    ctx.check()?;
    let n = s.y[0].len();
    let names = &p.columns;
    let mut out = AnalysisResult::new(Module::Models, tf!("Modelo VAR({}) · {}", m.lags, names.join(", ")));
    out.subtitle = tf!("Series {}", change_label(p.change));
    let root = m.largest_root();
    out.metrics = vec![
        Metric::new("lags", t!("Retardos"), m.lags).format(Nf::Integer),
        Metric::new("aic", "AIC", m.aic),
        Metric::new("bic", "BIC", m.bic),
        Metric::new("root", t!("Raíz mayor"), root),
        Metric::new("n", t!("Observaciones usadas"), m.n).format(Nf::Integer),
    ];

    // Forecasts, with the levels rebuilt when the series were differenced.
    let (mean, se) = m.forecast(h);
    let fx = future_axis(&s.x, s.axis, h);
    let jx = join_x(s.x[n - 1], &fx);
    let from = n.saturating_sub((4 * h).max(40));
    let mut heads: Vec<(String, Nf)> = vec![(t!("Momento").to_string(), Nf::Auto)];
    for name in names {
        heads.extend([(name.clone(), Nf::Auto), (tf!("{}: 95 % inf.", name), Nf::Auto), (tf!("{}: 95 % sup.", name), Nf::Auto)]);
        if p.change != Change::None {
            heads.push((tf!("{}: nivel", name), Nf::Auto));
        }
    }
    let mut table = ResultTable::new("forecast", t!("Previsión"), &heads.iter().map(|(a, b)| (a.as_str(), *b)).collect::<Vec<_>>());
    let q = stataxis_stats::dist::norm_quantile(0.975);
    let mut rows: Vec<Vec<Cell>> = fx.iter().map(|x| vec![stamp(*x, s.axis)]).collect();
    for i in 0..k {
        let side = |z: f64| mean[i].iter().zip(&se[i]).map(|(m, s)| m + z * q * s).collect::<Vec<f64>>();
        let (lo, hi) = (side(-1.0), side(1.0));
        let mut level = s.level[i][s.level[i].len() - 1];
        for (j, row) in rows.iter_mut().enumerate() {
            row.extend([Cell::from(mean[i][j]), lo[j].into(), hi[j].into()]);
            level = if p.change == Change::LogDiff { level * mean[i][j].exp() } else { level + mean[i][j] };
            if p.change != Change::None {
                row.push(level.into());
            }
        }
        let join = |v: &[f64]| [&[s.y[i][n - 1]], v].concat();
        out.charts.push(
            line(&format!("forecast_{i}"), &tf!("Previsión de {}", names[i]), s.axis, vec![LineSeries::new(t!("Observado"), &s.x[from..], &s.y[i][from..]), LineSeries::new(t!("Previsión"), &jx, &join(&mean[i])).dashed()], vec![Band::new("95 %", &jx, &join(&lo), &join(&hi))], vec![], vec![])
                .labels(axis_label(s.axis), &names[i]),
        );
    }
    rows.into_iter().for_each(|r| table.push(r));
    out.tables.push(table);

    // Impulse responses.
    let (r, e) = (m.impulse(h)?, m.impulse_errors(h)?);
    ctx.check()?;
    let steps: Vec<f64> = (0..=h).map(|v| v as f64).collect();
    let mut strongest: Vec<(usize, usize, usize, f64)> = Vec::new();
    for i in 0..k {
        let mut series = Vec::new();
        let mut bands = Vec::new();
        for j in 0..k {
            let v: Vec<f64> = r.iter().map(|m| m[(i, j)]).collect();
            let w: Vec<f64> = e.iter().map(|m| q * m[(i, j)]).collect();
            if i != j {
                if let Some(top) = (0..=h).filter(|t| v[*t].abs() > w[*t] && w[*t] > 0.0).max_by(|a, b| v[*a].abs().total_cmp(&v[*b].abs())) {
                    strongest.push((j, i, top, v[top]));
                }
            }
            if k <= 3 {
                let (lo, hi): (Vec<f64>, Vec<f64>) = v.iter().zip(&w).map(|(v, w)| (v - w, v + w)).unzip();
                bands.push(Band::new(&names[j], &steps, &lo, &hi));
            }
            series.push(LineSeries::new(&names[j], &steps, &v));
        }
        out.charts.push(
            Chart::new(&format!("impulse_{i}"), tf!("Respuesta de {} a un impulso en cada serie", names[i]), ChartData::Line { series, bands, points: vec![], markers: vec![Marker::y(0.0, "")], x_axis: AxisKind::Value }).labels(t!("Periodos después del impulso"), t!("Respuesta")),
        );
    }
    let shares = &m.variance_shares(h)?[h - 1];
    out.charts.push(
        Chart::new(
            "shares",
            tf!("De dónde viene la incertidumbre en el periodo {}", h),
            ChartData::Bar { categories: names.clone(), series: (0..k).map(|j| BarSeries::new(&names[j], (0..k).map(|i| 100.0 * shares[(i, j)]).collect())).collect(), horizontal: true, stacked: true, markers: vec![], lines: vec![] },
        )
        .labels(t!("% de la varianza de la previsión"), t!("Serie prevista")),
    );

    let mut spec = vec![(t!("Término"), Nf::Auto)];
    spec.extend(names.iter().map(|n| (n.as_str(), Nf::Auto)));
    let mut coefficients = ResultTable::new("coefficients", t!("Coeficientes de cada ecuación"), &spec);
    let mut errors = ResultTable::new("errors", t!("Errores estándar de los coeficientes"), &spec).section(Section::Diagnostics);
    for a in 0..m.coefficients.nrows() {
        let name = if a == 0 { t!("(Constante)").to_string() } else { tf!("{} (retardo {})", names[(a - 1) % k], (a - 1) / k + 1) };
        let row = |f: &dyn Fn(usize) -> f64| std::iter::once(Cell::from(name.as_str())).chain((0..k).map(|i| f(i).into())).collect::<Vec<Cell>>();
        coefficients.push(row(&|i| m.coefficients[(a, i)]));
        errors.push(row(&|i| m.std_errors[(a, i)]));
    }
    out.tables.extend([coefficients, errors]);
    let mut table = ResultTable::new("causality", t!("Causalidad de Granger dentro del modelo"), &[(t!("Causa"), Nf::Auto), (t!("Efecto"), Nf::Auto), ("F", Nf::Auto), (t!("Valor p"), Nf::PValue)]);
    for j in 0..k {
        for i in (0..k).filter(|i| *i != j) {
            let c = m.causality(j, i)?;
            table.push(vec![names[j].as_str().into(), names[i].as_str().into(), c.0.into(), c.3.into()]);
        }
    }
    out.tables.push(table);

    out.assumptions.push(if root < 1.0 {
        check("stable", t!("Modelo estable"), Status::Ok, tf!("La raíz mayor es {}: los impulsos se apagan.", num(root, 3)))
    } else {
        check("stable", t!("Modelo estable"), Status::Violated, tf!("La raíz mayor es {}: los impulsos no se apagan y la previsión se dispara. Usa diferencias.", num(root, 3)))
    });
    let params = json!({ "time": p.time, "columns": p.columns, "change": p.change, "lags": p.lags, "horizon": p.horizon });
    stationary(&mut out, &s, names, p.change, "models.var", params)?;
    let depth = (m.lags + 6).min(m.n / 4).max(m.lags + 1);
    let (w, _, pv) = m.whiteness(depth)?;
    let c = if pv >= 0.05 {
        check("whiteness", t!("Residuos sin autocorrelación"), Status::Ok, tf!("Portmanteau hasta el retardo {}: {}.", depth, p_value(pv)))
    } else {
        check("whiteness", t!("Residuos sin autocorrelación"), if pv < 0.001 { Status::Violated } else { Status::Warn }, tf!("Portmanteau hasta el retardo {}: {}. Queda estructura sin recoger: prueba con más retardos.", depth, p_value(pv)))
    };
    out.assumptions.push(with(c, w, pv));
    out.tables.extend(choice.table);

    strongest.sort_by(|a, b| (b.3 / s_dev(&m, b.1)).abs().total_cmp(&(a.3 / s_dev(&m, a.1)).abs()));
    for (j, i, at, v) in strongest.iter().take(3) {
        let step = if *at == 0 { t!("en el mismo periodo").to_string() } else { tf!("en el periodo {}", at) };
        out.interpretation.push(if *v > 0.0 {
            tf!("Un impulso en {} sube {}: el mayor efecto claro es {} {}.", names[*j], names[*i], auto(*v), step)
        } else {
            tf!("Un impulso en {} baja {}: el mayor efecto claro es {} {}.", names[*j], names[*i], auto(*v), step)
        });
    }
    if strongest.is_empty() {
        out.interpretation.push(t!("Ninguna serie responde con claridad a los impulsos de las demás.").into());
    }
    for i in 0..k {
        let (j, v) = (0..k).filter(|j| *j != i).map(|j| (j, shares[(i, j)])).fold((0, 0.0), |a, b| if b.1 > a.1 { b } else { a });
        if v >= 0.1 {
            out.interpretation.push(tf!("{} explica el {} de la incertidumbre de {} en el periodo {}.", names[j], pct(v, 0), names[i], h));
        }
    }
    out.interpretation.push(tf!("El orden importa: en el mismo periodo cada serie solo recibe el impulso de las anteriores ({}).", names.join(" → ")));
    out.interpretation.extend(s.notes);
    out.payload = json!({ "lags": m.lags, "root": root });
    Ok(out)
}

fn s_dev(m: &Var, i: usize) -> f64 {
    m.sigma[(i, i)].sqrt()
}
