//! Time series analyses: parameters in, displayable result out.

use stataxis_core::{t, tf};
use crate::analysis::check;
use crate::arima::{self, Order};
use crate::decompose::{self, smoothing_forecast};
use crate::smoothing::{self, Classic};
use crate::{garch, tsa};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;
use stataxis_core::format::{auto, num, p_value, pct};
use stataxis_core::table::{iso_date, ColumnData};
use stataxis_core::{
    AnalysisResult, AssumptionCheck, AxisKind, Band, BarSeries, Cell, Chart, ChartData, LineSeries, Marker, Metric, Module,
    NumberFormat as Nf, PointSet, QuickAction, Result, ResultTable, RunContext, Section, StatError, Status, Table,
};
use stataxis_stats::descriptive::{mean, std_dev};
use stataxis_stats::normality::{qq_plot, recommended};

const DAY: i64 = 86_400_000;

/// Ordered series with its time axis.
pub(crate) struct Series {
    /// Epoch milliseconds, or the position when there is no time column.
    pub x: Vec<f64>,
    pub y: Vec<f64>,
    pub exog: Vec<Vec<f64>>,
    pub axis: AxisKind,
    pub notes: Vec<String>,
}

pub(crate) fn load(t: &Table, time: Option<&String>, value: &str, exog: &[String]) -> Result<Series> {
    let y = t.numeric(value)?;
    let xs: Vec<&[f64]> = exog.iter().map(|e| t.numeric(e)).collect::<Result<_>>()?;
    let n = y.len();
    let mut notes = Vec::new();
    let (key, axis): (Vec<Option<f64>>, AxisKind) = match time.filter(|t| !t.is_empty()) {
        None => ((0..n).map(|i| Some(i as f64 + 1.0)).collect(), AxisKind::Value),
        Some(c) => match &t.column(c)?.data {
            ColumnData::Datetime(v) => (v.iter().map(|m| m.map(|m| m as f64)).collect(), AxisKind::Time),
            ColumnData::Numeric(v) => (v.iter().map(|x| x.is_finite().then_some(*x)).collect(), AxisKind::Value),
            ColumnData::Categorical { .. } => {
                return Err(StatError::invalid(tf!("«{}» es texto; conviértela a fecha en la receta para usarla como eje temporal.", c)));
            }
        },
    };
    let mut rows: Vec<(f64, usize)> = key.iter().enumerate().filter_map(|(i, k)| k.map(|k| (k, i))).collect();
    if rows.len() < n {
        notes.push(tf!("Se han omitido {} filas sin fecha.", n - rows.len()));
    }
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut s = Series { x: vec![], y: vec![], exog: vec![vec![]; xs.len()], axis, notes: vec![] };
    let (mut duplicates, mut missing) = (0, 0);
    let mut i = 0;
    while i < rows.len() {
        let mut j = i;
        while j < rows.len() && rows[j].0 == rows[i].0 {
            j += 1;
        }
        let group: Vec<usize> = rows[i..j].iter().map(|r| r.1).collect();
        duplicates += group.len() - 1;
        let valid: Vec<f64> = group.iter().map(|r| y[*r]).filter(|v| v.is_finite()).collect();
        s.x.push(rows[i].0);
        if valid.is_empty() {
            missing += 1;
            s.y.push(f64::NAN);
        } else {
            s.y.push(valid.iter().sum());
        }
        for (o, x) in s.exog.iter_mut().zip(&xs) {
            let v: Vec<f64> = group.iter().map(|r| x[*r]).filter(|v| v.is_finite()).collect();
            o.push(if v.is_empty() { f64::NAN } else { mean(&v) });
        }
        i = j;
    }
    if duplicates > 0 {
        notes.push(tf!("Había {} filas con fecha repetida: los valores de cada fecha se han sumado.", duplicates));
    }
    // Leading and trailing gaps are dropped; inner gaps are interpolated.
    let Some(first) = s.y.iter().position(|v| v.is_finite()) else {
        return Err(StatError::insufficient(t!("el análisis de la serie"), 10, 0));
    };
    let last = s.y.iter().rposition(|v| v.is_finite()).unwrap_or(first);
    s.x = s.x[first..=last].to_vec();
    s.y = s.y[first..=last].to_vec();
    s.exog = s.exog.into_iter().map(|e| e[first..=last].to_vec()).collect();
    if missing > 0 {
        notes.push(tf!("{} valores ausentes: los interiores se han interpolado linealmente.", missing));
    }
    interpolate(&mut s.y);
    for (e, name) in s.exog.iter_mut().zip(exog) {
        if e.iter().all(|v| v.is_nan()) {
            return Err(StatError::invalid(tf!("La variable exógena «{}» no tiene valores.", name)));
        }
        if e.iter().any(|v| v.is_nan()) {
            notes.push(tf!("Se han interpolado huecos en «{}».", name));
        }
        interpolate(e);
    }
    s.notes = notes;
    if s.y.len() < 10 {
        return Err(StatError::insufficient(t!("el análisis de la serie"), 10, s.y.len()));
    }
    Ok(s)
}

/// Linear interpolation; edges repeat the closest value.
pub(crate) fn interpolate(v: &mut [f64]) {
    let known: Vec<usize> = (0..v.len()).filter(|i| v[*i].is_finite()).collect();
    let (Some(first), Some(last)) = (known.first().copied(), known.last().copied()) else { return };
    let (a, b) = (v[first], v[last]);
    v[..first].fill(a);
    v[last + 1..].fill(b);
    for w in known.windows(2) {
        let (i, j) = (w[0], w[1]);
        for k in i + 1..j {
            v[k] = v[i] + (v[j] - v[i]) * (k - i) as f64 / (j - i) as f64;
        }
    }
}

fn civil(ms: i64) -> (i64, i64, i64) {
    let s = iso_date(ms);
    let mut it = s[..10.min(s.len())].rsplitn(3, '-').map(|p| p.parse::<i64>().unwrap_or(1));
    let (d, m, y) = (it.next().unwrap_or(1), it.next().unwrap_or(1), it.next().unwrap_or(1970));
    (y, m, d)
}

/// Continues the axis with the usual step, honouring calendar months.
pub(crate) fn future_axis(x: &[f64], axis: AxisKind, h: usize) -> Vec<f64> {
    let mut steps: Vec<f64> = x.windows(2).map(|w| w[1] - w[0]).collect();
    steps.sort_by(f64::total_cmp);
    let step = steps.get(steps.len() / 2).copied().unwrap_or(1.0);
    let last = x.last().copied().unwrap_or(0.0);
    let days = step / DAY as f64;
    let months = if axis != AxisKind::Time {
        0
    } else if (28.0..=31.0).contains(&days) {
        1
    } else if (89.0..=92.0).contains(&days) {
        3
    } else if (365.0..=366.0).contains(&days) {
        12
    } else {
        0
    };
    if months == 0 {
        return (1..=h).map(|i| last + step * i as f64).collect();
    }
    let (y, m, _) = civil(last as i64);
    // The largest day seen keeps month-end series at month end.
    let day = x.iter().map(|v| civil(*v as i64).2).max().unwrap_or(1);
    (1..=h as i64)
        .map(|i| {
            let k = y * 12 + (m - 1) + i * months;
            let (y, m) = (k.div_euclid(12), k.rem_euclid(12) + 1);
            let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
            let len = match m {
                2 => 28 + i64::from(leap),
                4 | 6 | 9 | 11 => 30,
                _ => 31,
            };
            stataxis_core::table::epoch_ms(y, m, day.min(len)) as f64
        })
        .collect()
}

pub(crate) fn stamp(x: f64, axis: AxisKind) -> Cell {
    match axis {
        AxisKind::Time => iso_date(x as i64).into(),
        AxisKind::Value => x.into(),
    }
}

pub(crate) fn line(id: &str, title: &str, axis: AxisKind, series: Vec<LineSeries>, bands: Vec<Band>, points: Vec<PointSet>, markers: Vec<Marker>) -> Chart {
    Chart::new(id, title, ChartData::Line { series, bands, points, markers, x_axis: axis }).labels(if axis == AxisKind::Time { t!("Fecha") } else { t!("Periodo") }, "")
}

pub(crate) fn correlogram(id: &str, title: &str, r: &[f64], n: usize) -> Chart {
    let bound = 1.96 / (n as f64).sqrt();
    Chart::new(
        id,
        title,
        ChartData::Bar {
            categories: (1..r.len()).map(|k| k.to_string()).collect(),
            series: vec![BarSeries { name: title.into(), values: r[1..].to_vec(), ..Default::default() }],
            horizontal: false,
            stacked: false,
            markers: vec![Marker::y(bound, "95 %"), Marker::y(-bound, "")],
            lines: vec![],
        },
    )
    .labels(t!("Retardo"), t!("Correlación"))
    .section(Section::Diagnostics)
}

fn acf_lags(n: usize, period: usize) -> usize {
    (10.0 * (n as f64).log10()).ceil().max(2.0 * period.min(60) as f64).min(n as f64 / 2.0 - 1.0).max(1.0) as usize
}

/// Unit root table and traffic light.
fn stationarity(y: &[f64]) -> Result<(ResultTable, AssumptionCheck, usize)> {
    let mut table = ResultTable::new(
        "stationarity",
        t!("Contrastes de estacionariedad"),
        &[(t!("Contraste"), Nf::Auto), (t!("Hipótesis nula"), Nf::Auto), (t!("Retardos"), Nf::Integer), (t!("Estadístico"), Nf::Auto), (t!("Valor p"), Nf::PValue), (t!("Crítico 1 %"), Nf::Auto), (t!("Crítico 5 %"), Nf::Auto), (t!("Crítico 10 %"), Nf::Auto)],
    )
    .section(Section::Diagnostics);
    let mut push = |name: &str, null: &str, r: &tsa::UnitRoot| {
        table.push(vec![name.into(), null.into(), r.lags.into(), r.statistic.into(), r.p_value.into(), r.critical[0].into(), r.critical[1].into(), r.critical[2].into()]);
    };
    let adf = tsa::adf(y, false)?;
    push(t!("ADF (constante)"), t!("Raíz unitaria"), &adf);
    push(t!("ADF (constante y tendencia)"), t!("Raíz unitaria"), &tsa::adf(y, true)?);
    let kpss = tsa::kpss(y, false)?;
    push(t!("KPSS (nivel)"), t!("Estacionaria"), &kpss);
    let trend = tsa::kpss(y, true)?;
    push(t!("KPSS (tendencia)"), t!("Estacionaria en tendencia"), &trend);
    let detail = format!("ADF: {}; KPSS: {}", p_value(adf.p_value), kpss_p(&kpss));
    let (status, text, d) = match (adf.p_value < 0.05, kpss.p_value >= 0.05) {
        (true, true) => (Status::Ok, tf!("La serie es compatible con la estacionariedad ({}).", detail), 0),
        (false, false) => (Status::Violated, tf!("La serie no es estacionaria ({}): conviene diferenciarla antes de modelizar.", detail), 1),
        (true, false) => (Status::Warn, tf!("Los contrastes discrepan ({}): puede haber tendencia determinista o cambios de nivel.", detail), 1),
        (false, true) => (Status::Warn, tf!("Los contrastes no son concluyentes ({}): faltan datos para decidir.", detail), 0),
    };
    let mut c = check("stationarity", t!("Estacionariedad"), status, text);
    (c.statistic, c.p_value) = (Some(adf.statistic), Some(adf.p_value));
    Ok((table, c, d))
}

fn kpss_p(r: &tsa::UnitRoot) -> String {
    if r.p_value >= 0.1 {
        "p > 0,1".into()
    } else if r.p_value <= 0.01 {
        "p < 0,01".into()
    } else {
        p_value(r.p_value)
    }
}

// --------------------------------------------------------------- decompose

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct DecomposeParams {
    /// Columna de fecha u orden; vacía para usar el orden de las filas.
    #[serde(default)]
    pub time: Option<String>,
    /// Columna numérica de la serie.
    pub value: String,
    /// Periodos estacionales; vacío para detectarlos.
    #[serde(default)]
    pub periods: Vec<usize>,
}

pub fn decomposition(t: &Table, p: &DecomposeParams, ctx: &RunContext) -> Result<AnalysisResult> {
    let s = load(t, p.time.as_ref(), &p.value, &[])?;
    let n = s.y.len();
    let detected = decompose::detect_periods(&s.y);
    let requested = if p.periods.is_empty() { detected.clone() } else { p.periods.clone() };
    let periods = decompose::usable_periods(&requested, n);
    if periods.len() < requested.len() && !p.periods.is_empty() {
        return Err(StatError::invalid(tf!("Cada periodo debe ser mayor que 1 y caber al menos dos veces en la serie ({} observaciones).", n)));
    }
    let mut out = AnalysisResult::new(Module::Models, tf!("Descomposición de {}", p.value));
    out.metrics.push(Metric::new("n", t!("Observaciones"), n).format(Nf::Integer));
    let draw = |id: &str, title: &str, v: &[f64]| line(id, title, s.axis, vec![LineSeries::new(title, &s.x, v)], vec![], vec![], vec![]);
    let adjusted: Vec<f64>;
    if periods.is_empty() {
        out.subtitle = t!("Sin estacionalidad detectada").into();
        out.interpretation.push(t!("No se detecta un patrón estacional estable, así que no se separan componentes.").into());
        adjusted = s.y.clone();
    } else {
        let d = decompose::mstl(&s.y, &periods)?;
        ctx.check()?;
        let list = periods.iter().map(usize::to_string).collect::<Vec<_>>().join(", ");
        out.subtitle = tf!("MSTL con periodos {}", list);
        out.metrics.push(Metric::new("trend_strength", t!("Fuerza de la tendencia"), d.trend_strength));
        for (k, (per, _)) in d.seasonal.iter().enumerate() {
            out.metrics.push(Metric::new(&format!("seasonal_strength_{per}"), &tf!("Fuerza estacional ({})", per), d.seasonal_strength[k]));
        }
        out.charts.push(draw("trend", t!("Tendencia"), &d.trend));
        for (per, v) in &d.seasonal {
            out.charts.push(draw(&format!("seasonal_{per}"), &tf!("Estacionalidad de periodo {}", per), v));
            // Average profile over the last complete cycles.
            let cycles = n / per;
            let start = n - cycles * per;
            let profile: Vec<f64> = (0..*per).map(|i| (0..cycles).map(|c| v[start + c * per + i]).sum::<f64>() / cycles as f64).collect();
            if *per <= 60 {
                out.charts.push(
                    Chart::new(
                        &format!("profile_{per}"),
                        tf!("Perfil medio del ciclo de {}", per),
                        ChartData::Bar { categories: (1..=*per).map(|i| i.to_string()).collect(), series: vec![BarSeries { name: t!("Efecto").into(), values: profile, ..Default::default() }], horizontal: false, stacked: false, markers: vec![], lines: vec![] },
                    )
                    .labels(t!("Posición en el ciclo"), t!("Efecto")),
                );
            }
        }
        out.charts.push(draw("remainder", t!("Residuo"), &d.remainder));
        let word = |v: f64| if v > 0.8 { t!("muy marcada") } else if v > 0.5 { t!("clara") } else if v > 0.3 { t!("moderada") } else { t!("débil") };
        out.interpretation.push(tf!("La tendencia es {} (fuerza {}).", word(d.trend_strength), num(d.trend_strength, 2)));
        for (k, (per, v)) in d.seasonal.iter().enumerate() {
            let (lo, hi) = v.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), x| (a.min(*x), b.max(*x)));
            out.interpretation.push(tf!("La estacionalidad de periodo {} es {} (fuerza {}) y mueve la serie entre {} y {} unidades.", per, word(d.seasonal_strength[k]), num(d.seasonal_strength[k], 2), auto(lo), auto(hi)));
        }
        adjusted = (0..n).map(|i| d.trend[i] + d.remainder[i]).collect();
        let rows = decompose::outliers(&d.remainder);
        out.payload = json!({ "periods": periods, "detected": detected, "outliers": rows.len() });
        push_events(&mut out, &s, &rows, &decompose::changepoints(&adjusted));
    }
    if periods.is_empty() {
        let m = mean(&s.y);
        let level: Vec<f64> = s.y.iter().map(|v| v - m).collect();
        let rows = decompose::outliers(&level);
        out.payload = json!({ "periods": periods, "detected": detected, "outliers": rows.len() });
        push_events(&mut out, &s, &rows, &decompose::changepoints(&adjusted));
    }
    let lags = acf_lags(n, periods.first().copied().unwrap_or(1));
    out.charts.push(correlogram("acf", t!("Autocorrelación (ACF)"), &tsa::acf(&s.y, lags), n));
    out.charts.push(correlogram("pacf", t!("Autocorrelación parcial (PACF)"), &tsa::pacf(&s.y, lags), n));
    if n >= 12 {
        let (table, c, _) = stationarity(&s.y)?;
        out.tables.push(table);
        out.interpretation.push(c.explanation.clone());
        out.assumptions.push(c);
    }
    let cycles = periods.last().map_or(0, |p| n / p);
    if !periods.is_empty() {
        out.assumptions.push(check(
            "cycles",
            t!("Ciclos completos"),
            if cycles >= 4 { Status::Ok } else { Status::Warn },
            tf!("La serie contiene {} ciclos completos del periodo más largo{}.", cycles, if cycles >= 4 { "" } else { t!("; el perfil estacional es poco preciso") }),
        ));
    }
    out.interpretation.extend(s.notes);
    Ok(out)
}

/// Adds the observed series with its anomalies and level shifts.
fn push_events(out: &mut AnalysisResult, s: &Series, outliers: &[usize], shifts: &[usize]) {
    out.metrics.push(Metric::new("outliers", t!("Atípicos"), outliers.len()).format(Nf::Integer));
    out.metrics.push(Metric::new("changepoints", t!("Cambios de nivel"), shifts.len()).format(Nf::Integer));
    let pick = |v: &[f64]| outliers.iter().map(|i| v[*i]).collect::<Vec<_>>();
    let points = if outliers.is_empty() { vec![] } else { vec![PointSet::new(t!("Atípicos"), &pick(&s.x), &pick(&s.y))] };
    let markers = shifts.iter().map(|i| Marker::x(s.x[*i], t!("Cambio de nivel"))).collect();
    out.charts.insert(0, line("series", t!("Serie observada"), s.axis, vec![LineSeries::new(t!("Observado"), &s.x, &s.y)], vec![], points, markers));
    if outliers.is_empty() && shifts.is_empty() {
        return;
    }
    let mut table = ResultTable::new("events", t!("Atípicos y cambios de nivel"), &[(t!("Tipo"), Nf::Auto), (t!("Momento"), Nf::Auto), (t!("Valor"), Nf::Auto)]);
    for i in shifts.iter().take(50) {
        table.push(vec![t!("Cambio de nivel").into(), stamp(s.x[*i], s.axis), s.y[*i].into()]);
    }
    for i in outliers.iter().take(100) {
        table.push(vec![t!("Atípico").into(), stamp(s.x[*i], s.axis), s.y[*i].into()]);
    }
    out.tables.push(table);
    if !outliers.is_empty() {
        out.interpretation.push(tf!("{} observaciones se apartan de lo esperado una vez descontadas tendencia y estacionalidad.", outliers.len()));
    }
}

// ---------------------------------------------------------------- forecast

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ForecastMethod {
    /// Compara los métodos en el tramo de validación y elige el mejor.
    #[default]
    Auto,
    /// ARIMA/SARIMA; con variables exógenas, ARIMAX.
    Arima,
    /// Suavizado exponencial sin estacionalidad.
    Ets,
    /// Descomposición MSTL con ETS sobre la serie desestacionalizada.
    MstlEts,
    /// Media constante de toda la serie.
    Mean,
    /// Paseo aleatorio: se repite el último valor.
    RandomWalk,
    /// Paseo aleatorio con deriva.
    Drift,
    /// Se repite el último ciclo estacional.
    SeasonalNaive,
    /// Tendencia lineal.
    Trend,
    /// Media de las últimas observaciones (`window`).
    MovingAverage,
    /// Suavizado exponencial simple.
    Exponential,
    /// Holt: nivel y tendencia.
    Holt,
    /// Holt-Winters con estacionalidad aditiva.
    HoltWinters,
    /// Holt-Winters con estacionalidad multiplicativa.
    HoltWintersMultiplicative,
}

impl ForecastMethod {
    fn label(self) -> &'static str {
        match self {
            Self::Auto => t!("Automático"),
            Self::Arima => "ARIMA",
            Self::Ets => "ETS",
            Self::MstlEts => "MSTL + ETS",
            Self::Mean => t!("Media constante"),
            Self::RandomWalk => t!("Paseo aleatorio"),
            Self::Drift => t!("Paseo aleatorio con deriva"),
            Self::SeasonalNaive => t!("Paseo aleatorio estacional"),
            Self::Trend => t!("Tendencia lineal"),
            Self::MovingAverage => t!("Media móvil"),
            Self::Exponential => t!("Suavizado exponencial simple"),
            Self::Holt => t!("Holt (nivel y tendencia)"),
            Self::HoltWinters => t!("Holt-Winters aditivo"),
            Self::HoltWintersMultiplicative => t!("Holt-Winters multiplicativo"),
        }
    }

    /// The classic method behind this choice, when it is one of them.
    fn classic(self, period: Option<usize>, window: Option<usize>) -> Result<Option<Classic>> {
        let seasonal = || period.ok_or_else(|| StatError::invalid(tf!("{} necesita un periodo estacional; indícalo en los periodos estacionales.", self.label())));
        Ok(Some(match self {
            Self::Auto | Self::Arima | Self::Ets | Self::MstlEts => return Ok(None),
            Self::Mean => Classic::Mean,
            Self::RandomWalk => Classic::RandomWalk,
            Self::Drift => Classic::Drift,
            Self::SeasonalNaive => Classic::SeasonalNaive(seasonal()?),
            Self::Trend => Classic::Trend,
            Self::MovingAverage => Classic::MovingAverage(window.or(period).unwrap_or(3)),
            Self::Exponential => Classic::Exponential,
            Self::Holt => Classic::Holt,
            Self::HoltWinters => Classic::HoltWinters { period: seasonal()?, multiplicative: false },
            Self::HoltWintersMultiplicative => Classic::HoltWinters { period: seasonal()?, multiplicative: true },
        }))
    }
}

fn default_horizon() -> usize {
    12
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ForecastParams {
    /// Columna de fecha u orden; vacía para usar el orden de las filas.
    #[serde(default)]
    pub time: Option<String>,
    /// Columna numérica que se pronostica.
    pub value: String,
    #[serde(default)]
    pub method: ForecastMethod,
    /// Periodos futuros que se pronostican.
    #[serde(default = "default_horizon")]
    pub horizon: usize,
    /// Últimas observaciones reservadas para validar (0: sin validación).
    #[serde(default)]
    pub holdout: Option<usize>,
    /// Periodos estacionales; vacío para detectarlos.
    #[serde(default)]
    pub periods: Vec<usize>,
    /// Órdenes ARIMA; vacío para elegirlos por AICc.
    #[serde(default)]
    pub order: Option<Order>,
    /// Observaciones de la media móvil; vacío para usar un ciclo completo (o 3).
    #[serde(default)]
    pub window: Option<usize>,
    /// Variables explicativas (solo ARIMAX).
    #[serde(default)]
    pub exog: Vec<String>,
    /// Valores futuros de cada variable explicativa, en el mismo orden que `exog`.
    #[serde(default)]
    pub future_exog: Vec<Vec<f64>>,
}

struct Path {
    label: String,
    fitted: Vec<f64>,
    mean: Vec<f64>,
    i80: (Vec<f64>, Vec<f64>),
    i95: (Vec<f64>, Vec<f64>),
    arima: Option<arima::ArimaFit>,
    aicc: Option<f64>,
    parameters: Vec<(&'static str, f64)>,
    /// Estimated quantities.
    count: usize,
}

#[derive(Debug, Clone, Copy)]
struct Accuracy {
    mae: f64,
    rmse: f64,
    mape: f64,
    smape: f64,
}

fn accuracy(actual: &[f64], predicted: &[f64]) -> Accuracy {
    let n = actual.len() as f64;
    let sum = |f: &dyn Fn(f64, f64) -> f64| actual.iter().zip(predicted).map(|(a, p)| f(*a, *p)).sum::<f64>() / n;
    Accuracy {
        mae: sum(&|a, p| (a - p).abs()),
        rmse: sum(&|a, p| (a - p).powi(2)).sqrt(),
        // Undefined when some actual value is zero.
        mape: if actual.contains(&0.0) { f64::NAN } else { sum(&|a, p| ((a - p) / a).abs()) },
        smape: sum(&|a, p| if a == p { 0.0 } else { 2.0 * (a - p).abs() / (a.abs() + p.abs()) }),
    }
}

/// One-step errors of a method on the series it was fitted to.
struct InSample {
    label: String,
    count: usize,
    rmse: f64,
    mae: f64,
    mape: f64,
    /// `ln(MSE) + 2k/n`, comparable between methods that start at different
    /// observations.
    aic: f64,
    bic: f64,
    whiteness: f64,
}

fn in_sample(y: &[f64], path: &Path) -> InSample {
    let (actual, fitted): (Vec<f64>, Vec<f64>) = y.iter().zip(&path.fitted).filter(|(_, f)| f.is_finite()).unzip();
    let a = accuracy(&actual, &fitted);
    let e: Vec<f64> = actual.iter().zip(&fitted).map(|(a, b)| a - b).collect();
    let (n, k) = (e.len() as f64, path.count as f64);
    let base = 2.0 * a.rmse.ln();
    let whiteness = if e.len() < 12 { f64::NAN } else { tsa::ljung_box(&e, 10.min(e.len() / 5), 0).p_value };
    InSample { label: path.label.clone(), count: path.count, rmse: a.rmse, mae: a.mae, mape: a.mape, aic: base + 2.0 * k / n, bic: base + k * n.ln() / n, whiteness }
}

struct Setup<'a> {
    params: &'a ForecastParams,
    periods: Vec<usize>,
    strength: f64,
    ctx: &'a RunContext,
}

impl Setup<'_> {
    /// Cycle used by the methods with a single seasonal pattern.
    fn cycle(&self) -> Option<usize> {
        self.periods.iter().copied().filter(|p| *p <= 60).max()
    }
}

fn run_method(m: ForecastMethod, y: &[f64], exog: &[Vec<f64>], future: &[Vec<f64>], h: usize, order: Option<Order>, s: &Setup) -> Result<Path> {
    match m {
        ForecastMethod::Arima | ForecastMethod::Auto => {
            let names = &s.params.exog;
            let fit = match order {
                Some(o) => arima::fit(y, exog, names, o, o.d + o.sd == 1, s.ctx)?,
                None => arima::auto(y, exog, names, s.cycle().unwrap_or(1), s.strength, s.ctx)?,
            };
            let f = fit.forecast(h, future)?;
            Ok(Path {
                label: if exog.is_empty() { fit.order.label() } else { tf!("{} con {} regresores", fit.order.label(), exog.len()) },
                fitted: fit.fitted.clone(),
                i80: f.interval(0.80),
                i95: f.interval(0.95),
                mean: f.mean,
                aicc: Some(fit.aicc),
                parameters: vec![],
                count: fit.parameters.len(),
                arima: Some(fit),
            })
        }
        ForecastMethod::Ets | ForecastMethod::MstlEts => {
            let periods = if m == ForecastMethod::MstlEts { decompose::usable_periods(&s.periods, y.len()) } else { vec![] };
            if m == ForecastMethod::MstlEts && periods.is_empty() {
                return Err(StatError::invalid(t!("MSTL + ETS necesita un periodo estacional; indícalo o usa ETS.")));
            }
            let f = smoothing_forecast(y, &periods, h)?;
            Ok(Path { label: f.label, fitted: f.fitted, mean: f.mean, i80: (f.low80, f.high80), i95: (f.low95, f.high95), arima: None, aicc: f.aicc, parameters: vec![], count: f.count })
        }
        m => {
            let how = m.classic(s.cycle(), s.params.window)?.unwrap_or(Classic::RandomWalk);
            let f = smoothing::project(y, how, h)?;
            Ok(Path { label: smoothing::label(how), i80: f.interval(0.80), i95: f.interval(0.95), fitted: f.fitted, mean: f.mean, arima: None, aicc: None, parameters: f.parameters, count: f.count })
        }
    }
}

pub fn forecast(t: &Table, p: &ForecastParams, ctx: &RunContext) -> Result<AnalysisResult> {
    let s = load(t, p.time.as_ref(), &p.value, &p.exog)?;
    let n = s.y.len();
    if p.horizon == 0 || p.horizon > 5_000 {
        return Err(StatError::invalid(t!("El horizonte debe estar entre 1 y 5.000 periodos.")));
    }
    if p.window.is_some_and(|w| w == 0 || w > n / 2) {
        return Err(StatError::invalid(tf!("La media móvil debe usar entre 1 y {} observaciones.", n / 2)));
    }
    if !p.exog.is_empty() && !matches!(p.method, ForecastMethod::Auto | ForecastMethod::Arima) {
        return Err(StatError::invalid(t!("Las variables explicativas solo se admiten con ARIMA (ARIMAX).")));
    }
    let holdout = p.holdout.unwrap_or_else(|| (n / 5).min(p.horizon.max(4)).min(n / 3));
    if holdout > n / 2 {
        return Err(StatError::invalid(tf!("El tramo de validación no puede superar la mitad de la serie ({} observaciones).", n / 2)));
    }
    let periods = if p.periods.is_empty() { decompose::detect_periods(&s.y) } else { p.periods.clone() };
    let periods = decompose::usable_periods(&periods, n - holdout);
    let strength = match periods.iter().copied().filter(|p| *p <= 60).max() {
        Some(per) => decompose::mstl(&s.y, &[per])?.seasonal_strength[0],
        None => 0.0,
    };
    let setup = Setup { params: p, periods: periods.clone(), strength, ctx };
    let train = n - holdout;
    let (y_train, y_test) = s.y.split_at(train);
    let cut = |from: usize, to: usize| s.exog.iter().map(|e| e[from..to].to_vec()).collect::<Vec<_>>();
    let candidates = match p.method {
        ForecastMethod::Auto if !p.exog.is_empty() => vec![ForecastMethod::Arima],
        ForecastMethod::Auto => {
            use ForecastMethod::{Arima, Drift, Ets, Exponential, Holt, HoltWinters, HoltWintersMultiplicative, Mean, MovingAverage, MstlEts, RandomWalk, SeasonalNaive, Trend};
            let mut all = vec![Ets, Arima, Mean, RandomWalk, Drift, Trend, MovingAverage, Exponential, Holt];
            if !periods.is_empty() {
                all.push(MstlEts);
            }
            if setup.cycle().is_some() {
                all.extend([SeasonalNaive, HoltWinters]);
                if s.y.iter().all(|v| *v > 0.0) {
                    all.push(HoltWintersMultiplicative);
                }
            }
            all
        }
        m => vec![m],
    };
    let mut scored: Vec<(ForecastMethod, Path, Accuracy)> = Vec::new();
    let mut failures = Vec::new();
    if holdout > 0 {
        for (i, m) in candidates.iter().enumerate() {
            ctx.check()?;
            ctx.progress(i as f64 / (candidates.len() + 1) as f64, t!("Validando métodos"));
            match run_method(*m, y_train, &cut(0, train), &cut(train, n), holdout, p.order, &setup) {
                Ok(path) => {
                    let a = accuracy(y_test, &path.mean);
                    scored.push((*m, path, a));
                }
                Err(StatError::Cancelled) => return Err(StatError::Cancelled),
                Err(e) if candidates.len() == 1 => return Err(e),
                Err(e) => failures.push(format!("{}: {e}", m.label())),
            }
        }
        scored.sort_by(|a, b| a.2.rmse.total_cmp(&b.2.rmse));
    }
    // Every method on the whole series, with the ARIMA orders already chosen.
    let chosen = p.order.or_else(|| scored.iter().find_map(|b| b.1.arima.as_ref()).map(|a| a.order));
    let mut whole: Vec<(ForecastMethod, InSample)> = Vec::new();
    if candidates.len() > 1 {
        ctx.progress(0.7, t!("Comparando métodos"));
        for m in &candidates {
            ctx.check()?;
            match run_method(*m, &s.y, &s.exog, &[], 1, chosen, &setup) {
                Ok(path) => whole.push((*m, in_sample(&s.y, &path))),
                Err(StatError::Cancelled) => return Err(StatError::Cancelled),
                Err(e) if holdout == 0 => failures.push(format!("{}: {e}", m.label())),
                Err(_) => {}
            }
        }
        whole.sort_by(|a, b| a.1.aic.total_cmp(&b.1.aic));
    }
    let method = scored.first().map(|b| b.0).or(whole.first().map(|b| b.0)).unwrap_or(candidates[0]);
    let mut warned = None;
    let future = if p.exog.is_empty() {
        vec![]
    } else if p.future_exog.is_empty() {
        warned = Some(t!("No se han indicado valores futuros de las variables explicativas: la previsión supone que se mantienen en la media de los últimos valores observados."));
        s.exog.iter().map(|e| vec![mean(&e[n - periods.first().copied().unwrap_or(1).min(n)..]); p.horizon]).collect()
    } else {
        p.future_exog.clone()
    };
    ctx.progress(0.8, t!("Ajustando el modelo final"));
    // The orders chosen on the training part are kept for the final fit.
    let order = p.order.or_else(|| scored.first().and_then(|b| b.1.arima.as_ref()).map(|a| a.order));
    let f = run_method(method, &s.y, &s.exog, &future, p.horizon, order, &setup)?;
    let residuals: Vec<f64> = match &f.arima {
        Some(a) => a.residuals.clone(),
        None => s.y.iter().zip(&f.fitted).map(|(a, b)| a - b).filter(|v| v.is_finite()).collect(),
    };

    let mut out = AnalysisResult::new(Module::Models, tf!("Previsión de {}", p.value));
    out.subtitle = f.label.clone();
    if let Some((_, _, a)) = scored.first() {
        out.metrics.extend([
            Metric::new("mae", t!("MAE (validación)"), a.mae),
            Metric::new("rmse", t!("RMSE (validación)"), a.rmse),
            Metric::new("mape", t!("MAPE (validación)"), a.mape).format(Nf::Percent),
            Metric::new("smape", t!("sMAPE (validación)"), a.smape).format(Nf::Percent),
        ]);
    }
    if let Some(a) = f.aicc {
        out.metrics.push(Metric::new("aicc", "AICc", a));
    }
    out.metrics.push(Metric::new("n", t!("Observaciones"), n).format(Nf::Integer));

    let fx = future_axis(&s.x, s.axis, p.horizon);
    // The band starts at the last observation so that both parts connect.
    let join = |v: &[f64]| [&[s.y[n - 1]], v].concat();
    let jx = join_x(s.x[n - 1], &fx);
    out.charts.push(
        line(
            "forecast",
            t!("Previsión con bandas del 80 % y 95 %"),
            s.axis,
            vec![
                LineSeries::new(t!("Observado"), &s.x, &s.y),
                LineSeries::new(t!("Ajustado"), &s.x, &f.fitted).dashed(),
                LineSeries::new(t!("Previsión"), &jx, &join(&f.mean)),
            ],
            vec![Band::new("95 %", &jx, &join(&f.i95.0), &join(&f.i95.1)), Band::new("80 %", &jx, &join(&f.i80.0), &join(&f.i80.1))],
            vec![],
            if holdout > 0 { vec![Marker::x(s.x[train], t!("Inicio de validación"))] } else { vec![] },
        )
        .labels(if s.axis == AxisKind::Time { t!("Fecha") } else { t!("Periodo") }, &p.value),
    );
    let mut table = ResultTable::new(
        "forecast",
        t!("Previsión"),
        &[(t!("Momento"), Nf::Auto), (t!("Previsión"), Nf::Auto), ("80 % inf.", Nf::Auto), ("80 % sup.", Nf::Auto), ("95 % inf.", Nf::Auto), ("95 % sup.", Nf::Auto)],
    );
    for i in 0..p.horizon.min(500) {
        table.push(vec![stamp(fx[i], s.axis), f.mean[i].into(), f.i80.0[i].into(), f.i80.1[i].into(), f.i95.0[i].into(), f.i95.1[i].into()]);
    }
    out.tables.push(table);
    if let Some(a) = &f.arima {
        let mut table = ResultTable::new("parameters", t!("Parámetros del modelo"), &[(t!("Parámetro"), Nf::Auto), (t!("Estimación"), Nf::Auto), (t!("Error est."), Nf::Auto), ("z", Nf::Auto), (t!("Valor p"), Nf::PValue)]);
        for q in &a.parameters {
            table.push(vec![q.name.as_str().into(), q.estimate.into(), q.std_error.into(), q.z.into(), q.p_value.into()]);
        }
        table.push(vec!["σ²".into(), a.sigma2.into(), Cell::Null, Cell::Null, Cell::Null]);
        out.tables.push(table);
    }
    if !f.parameters.is_empty() {
        let mut table = ResultTable::new("parameters", t!("Parámetros del modelo"), &[(t!("Parámetro"), Nf::Auto), (t!("Estimación"), Nf::Auto)]);
        f.parameters.iter().for_each(|(name, v)| table.push(vec![(*name).into(), (*v).into()]));
        out.tables.push(table);
    }
    if !whole.is_empty() {
        let mut table = ResultTable::new(
            "comparison",
            t!("Comparación de modelos con toda la serie (previsiones a un periodo)"),
            &[(t!("Método"), Nf::Auto), ("RMSE", Nf::Auto), ("MAE", Nf::Auto), ("MAPE", Nf::Percent), (t!("Parámetros"), Nf::Integer), ("AIC", Nf::Auto), ("BIC", Nf::Auto), (t!("p de Ljung-Box"), Nf::PValue)],
        )
        .section(Section::Validation);
        for (i, (m, a)) in whole.iter().enumerate() {
            if *m == method {
                table.strong.push(i);
            }
            table.push(vec![a.label.as_str().into(), a.rmse.into(), a.mae.into(), a.mape.into(), a.count.into(), a.aic.into(), a.bic.into(), a.whiteness.into()]);
        }
        out.tables.push(table);
    }
    if !scored.is_empty() {
        let mut table = ResultTable::new(
            "accuracy",
            &tf!("Error en las últimas {} observaciones", holdout),
            &[(t!("Método"), Nf::Auto), ("MAE", Nf::Auto), ("RMSE", Nf::Auto), ("MAPE", Nf::Percent), ("sMAPE", Nf::Percent)],
        )
        .section(Section::Validation);
        for (_, path, a) in &scored {
            table.push(vec![path.label.as_str().into(), a.mae.into(), a.rmse.into(), a.mape.into(), a.smape.into()]);
        }
        let per = periods.last().copied().unwrap_or(1);
        let naive: Vec<f64> = (0..holdout).map(|i| y_train[train - per + i % per]).collect();
        let a = accuracy(y_test, &naive);
        table.push(vec![if per > 1 { t!("Referencia: repetir el último ciclo") } else { t!("Referencia: repetir el último valor") }.into(), a.mae.into(), a.rmse.into(), a.mape.into(), a.smape.into()]);
        out.tables.push(table);
        let (_, best, acc) = &scored[0];
        let from = train.saturating_sub(4 * holdout);
        let tx = &s.x[train..];
        out.charts.push(
            line(
                "holdout",
                t!("Validación: observado frente a previsto"),
                s.axis,
                vec![LineSeries::new(t!("Observado"), &s.x[from..], &s.y[from..]), LineSeries::new(&best.label, tx, &best.mean).dashed()],
                vec![Band::new("95 %", tx, &best.i95.0, &best.i95.1)],
                vec![],
                vec![Marker::x(s.x[train], t!("Inicio de validación"))],
            )
            .section(Section::Validation),
        );
        let covered = (0..holdout).filter(|i| y_test[*i] >= best.i95.0[*i] && y_test[*i] <= best.i95.1[*i]).count();
        let share = covered as f64 / holdout as f64;
        out.assumptions.push(check(
            "coverage",
            t!("Cobertura del intervalo"),
            if share >= 0.85 { Status::Ok } else if share >= 0.6 { Status::Warn } else { Status::Violated },
            tf!("El {} de las observaciones de validación cae dentro del intervalo del 95 %.", pct(share, 0)),
        ));
        let better = acc.rmse < a.rmse;
        out.assumptions.push(check(
            "benchmark",
            t!("Mejora sobre la referencia"),
            if better { Status::Ok } else { Status::Warn },
            if better {
                tf!("El modelo reduce el RMSE un {} respecto a repetir el pasado.", pct(1.0 - acc.rmse / a.rmse, 0))
            } else {
                t!("El modelo no mejora a la referencia ingenua en el tramo de validación: desconfía de su detalle.").to_string()
            },
        ));
    }
    residual_diagnostics(&mut out, &residuals, f.arima.as_ref().map_or(0, |a| a.order.p + a.order.q + a.order.sp + a.order.sq), periods.first().copied().unwrap_or(1));
    let (a, b) = (f.mean[0], f.mean[p.horizon - 1]);
    out.interpretation.push(tf!("{} pronostica {} para el primer periodo y {} para el último del horizonte (intervalo del 95 %: de {} a {}).", f.label, auto(a), auto(b), auto(f.i95.0[p.horizon - 1]), auto(f.i95.1[p.horizon - 1])));
    if whole.len() > 1 {
        out.interpretation.push(if scored.is_empty() {
            tf!("Se han comparado {} métodos y se ha elegido el de menor AIC.", whole.len())
        } else {
            tf!("Se han comparado {} métodos y se ha elegido el de menor RMSE en las observaciones reservadas.", scored.len())
        });
    }
    if let Some((_, _, a)) = scored.first() {
        out.interpretation.push(tf!("En las {} observaciones reservadas el error medio absoluto fue {}{}.", holdout, auto(a.mae), if a.mape.is_finite() { tf!(" ({} en términos relativos)", pct(a.mape, 1)) } else { String::new() }));
    }
    if !periods.is_empty() {
        out.interpretation.push(tf!("Estacionalidad considerada: {}.", periods.iter().map(usize::to_string).collect::<Vec<_>>().join(", ")));
    }
    if let Some(w) = warned {
        out.assumptions.push(check("future_exog", t!("Valores futuros de los regresores"), Status::Warn, w));
    }
    out.interpretation.extend(failures.into_iter().map(|f| tf!("Método descartado. {}", f)));
    out.interpretation.extend(s.notes);
    out.payload = json!({ "method": method, "periods": periods, "holdout": holdout, "n": n, "order": f.arima.as_ref().map(|a| a.order) });
    Ok(out)
}

// ------------------------------------------------------------------ smooth

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Smoother {
    /// Media de las observaciones de alrededor.
    #[default]
    Centred,
    /// Media de las últimas observaciones.
    Trailing,
    /// Media de las últimas observaciones, con más peso a las recientes.
    Weighted,
    /// Media ponderada exponencialmente (`alpha`).
    Exponential,
    /// Mediana de las observaciones de alrededor: resiste los atípicos.
    Median,
    /// Media de Spencer de 15 puntos.
    Spencer,
}

fn default_window() -> usize {
    5
}

fn default_smoothing() -> f64 {
    0.3
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SmoothParams {
    /// Columna de fecha u orden; vacía para usar el orden de las filas.
    #[serde(default)]
    pub time: Option<String>,
    /// Columna numérica de la serie.
    pub value: String,
    #[serde(default)]
    pub method: Smoother,
    /// Observaciones de cada media.
    #[serde(default = "default_window")]
    pub window: usize,
    /// Peso de la última observación en la media exponencial.
    #[serde(default = "default_smoothing")]
    pub alpha: f64,
}

pub fn smooth(t: &Table, p: &SmoothParams, _ctx: &RunContext) -> Result<AnalysisResult> {
    let s = load(t, p.time.as_ref(), &p.value, &[])?;
    let n = s.y.len();
    let k = p.window;
    let windowed = !matches!(p.method, Smoother::Exponential | Smoother::Spencer);
    if windowed && !(2..=n / 2).contains(&k) {
        return Err(StatError::invalid(tf!("La media móvil debe usar entre 2 y {} observaciones.", n / 2)));
    }
    if p.method == Smoother::Median && k % 2 == 0 {
        return Err(StatError::invalid(t!("La mediana móvil necesita un número impar de observaciones.")));
    }
    if p.method == Smoother::Exponential && !(p.alpha > 0.0 && p.alpha <= 1.0) {
        return Err(StatError::invalid(t!("El peso de la última observación debe ser mayor que 0 y no pasar de 1.")));
    }
    if p.method == Smoother::Spencer && n < 20 {
        return Err(StatError::insufficient(t!("la media de Spencer"), 20, n));
    }
    let (name, v) = match p.method {
        Smoother::Centred => (tf!("Media móvil centrada de {}", k), smoothing::centred(&s.y, k)),
        Smoother::Trailing => (tf!("Media de las últimas {} observaciones", k), smoothing::trailing(&s.y, &vec![1.0; k])),
        Smoother::Weighted => (tf!("Media ponderada de las últimas {} observaciones", k), smoothing::trailing(&s.y, &(1..=k).map(|i| i as f64).collect::<Vec<_>>())),
        Smoother::Exponential => (tf!("Media exponencial con peso {}", num(p.alpha, 2)), smoothing::exponential(&s.y, p.alpha)),
        Smoother::Median => (tf!("Mediana móvil de {}", k), smoothing::medians(&s.y, k)),
        Smoother::Spencer => (t!("Media de Spencer de 15 puntos").to_string(), smoothing::weighted(&s.y, &smoothing::SPENCER)),
    };
    let kept: Vec<usize> = (0..n).filter(|i| v[*i].is_finite()).collect();
    let pick = |v: &[f64]| kept.iter().map(|i| v[*i]).collect::<Vec<f64>>();
    let (x, y, line_y) = (pick(&s.x), pick(&s.y), pick(&v));
    let rest: Vec<f64> = y.iter().zip(&line_y).map(|(a, b)| a - b).collect();
    // Size of the steps between neighbours, before and after.
    let rough = |v: &[f64]| std_dev(&v.windows(2).map(|w| w[1] - w[0]).collect::<Vec<_>>());
    let calmer = 1.0 - rough(&line_y) / rough(&y);
    let mut out = AnalysisResult::new(Module::Models, tf!("Suavizado de {}", p.value));
    out.subtitle = name.clone();
    out.metrics = vec![
        Metric::new("last", t!("Último valor suavizado"), line_y[line_y.len() - 1]),
        Metric::new("calmer", t!("Reducción de los saltos"), calmer).format(Nf::Percent),
        Metric::new("rest", t!("Desviación alrededor de la línea"), std_dev(&rest)),
        Metric::new("n", t!("Observaciones"), n).format(Nf::Integer),
    ];
    out.charts.push(line("smooth", t!("Serie y línea suavizada"), s.axis, vec![LineSeries::new(t!("Observado"), &s.x, &s.y), LineSeries::new(&name, &x, &line_y)], vec![], vec![], vec![]));
    out.charts.push(line("rest", t!("Diferencia entre la serie y la línea"), s.axis, vec![LineSeries::new(t!("Diferencia"), &x, &rest)], vec![], vec![], vec![Marker::y(0.0, "")]));
    let mut table = ResultTable::new("values", t!("Valores suavizados"), &[(t!("Momento"), Nf::Auto), (t!("Observado"), Nf::Auto), (t!("Suavizado"), Nf::Auto), (t!("Diferencia"), Nf::Auto)]);
    for i in 0..x.len().min(1_000) {
        table.push(vec![stamp(x[i], s.axis), y[i].into(), line_y[i].into(), rest[i].into()]);
    }
    out.tables.push(table);
    let period = decompose::detect_periods(&s.y).into_iter().filter(|p| *p <= 60).max();
    if let (Some(m), true) = (period, matches!(p.method, Smoother::Centred | Smoother::Trailing)) {
        let whole = k % m == 0;
        out.assumptions.push(check(
            "cycle",
            t!("Ciclos completos en la ventana"),
            if whole { Status::Ok } else { Status::Warn },
            if whole {
                tf!("La ventana cubre ciclos completos de {}, así que la estacionalidad no deforma la línea.", m)
            } else {
                tf!("La serie tiene un ciclo de {}: con una ventana múltiplo de {} la línea dejaría de seguir la estacionalidad.", m, m)
            },
        ));
    }
    out.interpretation.push(if calmer > 0.0 {
        tf!("La línea reduce un {} los saltos entre observaciones consecutivas.", pct(calmer, 0))
    } else {
        t!("La línea no es más suave que la serie: usa una ventana mayor.").to_string()
    });
    let (first, last) = (line_y[0], line_y[line_y.len() - 1]);
    out.interpretation.push(tf!("Va de {} al principio a {} al final.", auto(first), auto(last)));
    if matches!(p.method, Smoother::Trailing | Smoother::Weighted | Smoother::Exponential) {
        out.interpretation.push(t!("Solo usa el pasado, así que va con retraso respecto a los cambios de la serie.").into());
    }
    out.interpretation.extend(s.notes);
    out.payload = json!({ "method": p.method, "last": last });
    Ok(out)
}

pub(crate) fn join_x(last: f64, fx: &[f64]) -> Vec<f64> {
    std::iter::once(last).chain(fx.iter().copied()).collect()
}

/// Residual correlogram, QQ-plot and the usual whiteness checks.
fn residual_diagnostics(out: &mut AnalysisResult, e: &[f64], fitted: usize, period: usize) {
    let n = e.len();
    if n < 12 {
        return;
    }
    let lags = acf_lags(n, period).min(40);
    out.charts.push(correlogram("residual_acf", t!("Autocorrelación de los residuos"), &tsa::acf(e, lags), n));
    push_qq(out, e);
    let l = if period > 1 { (2 * period).min(n / 5) } else { 10.min(n / 5) }.max(fitted + 1).max(1);
    let lb = tsa::ljung_box(e, l, fitted);
    let mut c = if lb.p_value >= 0.05 {
        check("whiteness", t!("Residuos sin autocorrelación"), Status::Ok, tf!("Ljung-Box con {} retardos: {}. No queda estructura temporal apreciable.", l, p_value(lb.p_value)))
    } else {
        check(
            "whiteness",
            t!("Residuos sin autocorrelación"),
            if lb.p_value < 0.001 { Status::Violated } else { Status::Warn },
            tf!("Ljung-Box con {} retardos: {}. Queda estructura sin modelizar y los intervalos pueden ser demasiado estrechos.", l, p_value(lb.p_value)),
        )
    };
    (c.statistic, c.p_value) = (Some(lb.statistic).filter(|v| v.is_finite()), Some(lb.p_value).filter(|v| v.is_finite()));
    out.assumptions.push(c);
    if let Ok((test, r)) = recommended(e) {
        let mut c = if r.p_value >= 0.05 {
            check("normality", t!("Normalidad de los residuos"), Status::Ok, tf!("{}: {}. Los intervalos son fiables.", test, p_value(r.p_value)))
        } else {
            check("normality", t!("Normalidad de los residuos"), Status::Warn, tf!("{}: {}. La previsión central es válida, pero los intervalos son aproximados.", test, p_value(r.p_value)))
        };
        (c.statistic, c.p_value) = (Some(r.statistic), Some(r.p_value));
        out.assumptions.push(c);
    }
}

fn push_qq(out: &mut AnalysisResult, e: &[f64]) {
    let q = qq_plot(e);
    out.charts.push(
        Chart::new(
            "residual_qq",
            t!("QQ-plot de los residuos"),
            ChartData::Scatter {
                points: vec![PointSet::new(t!("Residuos"), &q.theoretical, &q.sample)],
                lines: vec![LineSeries::new(t!("Referencia"), &q.theoretical, &q.line).dashed()],
                bands: vec![Band::new(t!("Banda 95%"), &q.theoretical, &q.lower, &q.upper)],
                markers: vec![],
                vectors: vec![],
            },
        )
        .labels(t!("Cuantiles teóricos"), t!("Residuo"))
        .section(Section::Diagnostics),
    );
}

// ------------------------------------------------------------------- garch

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ReturnsTransform {
    /// La columna ya contiene rentabilidades.
    #[default]
    None,
    /// Rentabilidades logarítmicas a partir de precios positivos.
    Log,
    /// Rentabilidades simples a partir de precios.
    Simple,
}

fn default_garch_horizon() -> usize {
    20
}
fn default_periods_per_year() -> f64 {
    252.0
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct GarchParams {
    /// Columna de fecha u orden; vacía para usar el orden de las filas.
    #[serde(default)]
    pub time: Option<String>,
    /// Columna de rentabilidades o de precios.
    pub value: String,
    #[serde(default)]
    pub transform: ReturnsTransform,
    /// Periodos futuros de volatilidad.
    #[serde(default = "default_garch_horizon")]
    pub horizon: usize,
    /// Periodos por año para anualizar (252 en datos diarios de mercado).
    #[serde(default = "default_periods_per_year")]
    pub periods_per_year: f64,
}

pub fn volatility(t: &Table, p: &GarchParams, _ctx: &RunContext) -> Result<AnalysisResult> {
    if p.horizon == 0 || p.horizon > 5_000 || !(p.periods_per_year > 0.0 && p.periods_per_year.is_finite()) {
        return Err(StatError::invalid(t!("Revisa el horizonte (1 a 5.000) y los periodos por año (mayor que 0).")));
    }
    let s = load(t, p.time.as_ref(), &p.value, &[])?;
    let (x, r) = match p.transform {
        ReturnsTransform::None => (s.x.clone(), s.y.clone()),
        k => {
            if s.y.iter().any(|v| *v <= 0.0) {
                return Err(StatError::invalid(t!("Los precios deben ser positivos para calcular rentabilidades.")));
            }
            let f = |w: &[f64]| if k == ReturnsTransform::Log { (w[1] / w[0]).ln() } else { w[1] / w[0] - 1.0 };
            (s.x[1..].to_vec(), s.y.windows(2).map(f).collect())
        }
    };
    let n = r.len();
    let g = garch::fit(&r)?;
    let annual = p.periods_per_year.sqrt();
    let vol: Vec<f64> = g.conditional_variance.iter().map(|v| v.sqrt() * annual).collect();
    let ahead: Vec<f64> = g.forecast(p.horizon).iter().map(|v| v.sqrt() * annual).collect();
    let long_run = g.unconditional_variance.sqrt() * annual;
    let mut out = AnalysisResult::new(Module::Models, tf!("Volatilidad GARCH(1,1) · {}", p.value));
    out.metrics = vec![
        Metric::new("persistence", t!("Persistencia (α + β)"), g.persistence),
        Metric::new("current_vol", t!("Volatilidad actual anualizada"), vol[n - 1]).format(Nf::Percent),
        Metric::new("long_run_vol", t!("Volatilidad de largo plazo"), long_run).format(Nf::Percent),
        Metric::new("half_life", t!("Vida media (periodos)"), g.half_life),
        Metric::new("aic", "AIC", g.aic),
        Metric::new("bic", "BIC", g.bic),
        Metric::new("n", t!("Observaciones"), n).format(Nf::Integer),
    ];
    let mut table = ResultTable::new("parameters", t!("Parámetros (errores robustos)"), &[(t!("Parámetro"), Nf::Auto), (t!("Estimación"), Nf::Auto), (t!("Error est."), Nf::Auto), (t!("Valor p"), Nf::PValue)]);
    for q in &g.parameters {
        table.push(vec![q.name.into(), q.estimate.into(), q.std_error.into(), q.p_value.into()]);
    }
    out.tables.push(table);
    let fx = future_axis(&x, s.axis, p.horizon);
    let mut table = ResultTable::new("forecast", t!("Volatilidad prevista"), &[(t!("Momento"), Nf::Auto), (t!("Volatilidad del periodo"), Nf::Percent), (t!("Anualizada"), Nf::Percent)]);
    for i in 0..p.horizon.min(500) {
        table.push(vec![stamp(fx[i], s.axis), (ahead[i] / annual).into(), ahead[i].into()]);
    }
    out.tables.push(table);
    let joined: Vec<f64> = std::iter::once(vol[n - 1]).chain(ahead.iter().copied()).collect();
    out.charts.push(line(
        "volatility",
        t!("Volatilidad condicional anualizada"),
        s.axis,
        vec![LineSeries::new(t!("Estimada"), &x, &vol), LineSeries::new(t!("Prevista"), &join_x(x[n - 1], &fx), &joined)],
        vec![],
        vec![],
        vec![Marker::y(long_run, t!("Largo plazo"))],
    ));
    let mu = g.parameters[0].estimate;
    let edge = |k: f64| g.conditional_variance.iter().map(|v| mu + k * v.sqrt()).collect::<Vec<_>>();
    out.charts.push(line("returns", t!("Rentabilidades y banda de ±2 desviaciones condicionales"), s.axis, vec![LineSeries::new(t!("Rentabilidad"), &x, &r)], vec![Band::new("± 2σ", &x, &edge(-2.0), &edge(2.0))], vec![], vec![]));
    let lags = acf_lags(n, 1);
    let squares: Vec<f64> = g.standardized.iter().map(|z| z * z).collect();
    let raw: Vec<f64> = r.iter().map(|v| (v - mu).powi(2)).collect();
    out.charts.push(correlogram("acf_squares_raw", t!("ACF de las rentabilidades al cuadrado"), &tsa::acf(&raw, lags), n));
    out.charts.push(correlogram("acf_squares", t!("ACF de los residuos estandarizados al cuadrado"), &tsa::acf(&squares, lags), n));
    push_qq(&mut out, &g.standardized);
    let before = tsa::ljung_box(&raw, 10, 0);
    let after = tsa::ljung_box(&squares, 10, 0);
    let light = |key: &str, name: &str, status: Status, text: String, r: &tsa::Portmanteau| AssumptionCheck { statistic: Some(r.statistic), p_value: Some(r.p_value), ..check(key, name, status, text) };
    out.assumptions.push(if before.p_value < 0.05 {
        light("arch", t!("Efectos ARCH"), Status::Ok, tf!("La volatilidad se agrupa en el tiempo ({}): el modelo está justificado.", p_value(before.p_value)), &before)
    } else {
        light("arch", t!("Efectos ARCH"), Status::Warn, tf!("No hay agrupación clara de la volatilidad ({}): una varianza constante podría bastar.", p_value(before.p_value)), &before)
    });
    out.assumptions.push(if after.p_value >= 0.05 {
        light("whiteness", t!("Varianza bien modelizada"), Status::Ok, tf!("No queda dependencia en los residuos al cuadrado ({}).", p_value(after.p_value)), &after)
    } else {
        light("whiteness", t!("Varianza bien modelizada"), Status::Warn, tf!("Queda dependencia en los residuos al cuadrado ({}).", p_value(after.p_value)), &after)
    });
    out.assumptions.push(check(
        "persistence",
        t!("Persistencia"),
        if g.persistence < 0.99 { Status::Ok } else { Status::Warn },
        if g.persistence < 0.99 { tf!("α + β = {}: la volatilidad vuelve a su nivel de largo plazo.", num(g.persistence, 3)) } else { tf!("α + β = {}: los choques apenas se disipan y el nivel de largo plazo es poco fiable.", num(g.persistence, 4)) },
    ));
    if p.transform == ReturnsTransform::None && r.iter().all(|v| *v > 0.0) {
        let mut c = check("returns", t!("Tipo de dato"), Status::Violated, tf!("Todos los valores de «{}» son positivos: parece una serie de precios, no de rentabilidades.", p.value));
        c.action = Some(QuickAction { label: t!("Usar rentabilidades logarítmicas").into(), kind: "models.garch".into(), params: json!({ "transform": "log" }), filter: None });
        out.assumptions.push(c);
    }
    let sd = std_dev(&r) * annual;
    out.interpretation.push(tf!("La volatilidad anualizada actual es del {}, {} que la de largo plazo ({}); la muestral es del {}.", pct(vol[n - 1], 1), if vol[n - 1] > long_run { t!("mayor") } else { t!("menor") }, pct(long_run, 1), pct(sd, 1)));
    out.interpretation.push(tf!("Un choque de volatilidad tarda unos {} periodos en reducirse a la mitad.", num(g.half_life, 1)));
    out.interpretation.push(tf!("En {} periodos el modelo espera una volatilidad anualizada del {}.", p.horizon, pct(ahead[p.horizon - 1], 1)));
    out.interpretation.extend(s.notes);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use stataxis_core::rng::{open_uniform, seeded_rng};
    use stataxis_core::table::epoch_ms;
    use stataxis_core::Column;

    fn monthly(n: usize) -> Table {
        let mut r = seeded_rng(1, 0);
        let dates = (0..n as i64).map(|i| Some(epoch_ms(2010 + i / 12, i % 12 + 1, 1))).collect();
        let x: Vec<f64> = (0..n).map(|_| open_uniform(&mut r)).collect();
        let y: Vec<f64> = (0..n).map(|i| 100.0 + 0.5 * i as f64 + 10.0 * (i as f64 / 12.0 * std::f64::consts::TAU).sin() + 5.0 * x[i] + open_uniform(&mut r)).collect();
        Table::new(vec![Column { name: "fecha".into(), data: ColumnData::Datetime(dates) }, Column::numeric("y", y), Column::numeric("x", x)])
    }

    fn params(method: ForecastMethod) -> ForecastParams {
        ForecastParams { time: Some("fecha".into()), value: "y".into(), method, horizon: 12, holdout: Some(12), periods: vec![12], order: None, window: None, exog: vec![], future_exog: vec![] }
    }

    #[test]
    fn decomposes_and_reports_stationarity() {
        let t = monthly(120);
        let r = decomposition(&t, &DecomposeParams { time: Some("fecha".into()), value: "y".into(), periods: vec![] }, &RunContext::default()).unwrap();
        assert!(r.metric("seasonal_strength_12").unwrap() > 0.8);
        assert_eq!(r.charts[0].id, "series");
        assert_eq!(r.tables.iter().find(|t| t.id == "stationarity").unwrap().rows.len(), 4);
    }

    #[test]
    fn forecasts_beat_the_benchmark() {
        let t = monthly(120);
        let r = forecast(&t, &params(ForecastMethod::MstlEts), &RunContext::default()).unwrap();
        assert!(r.metric("mape").unwrap() < 0.05);
        assert_eq!(r.tables[0].rows[0][0], Cell::from("2020-01-01"));
        let o = Order { q: 1, sd: 1, sq: 1, period: 12, ..Order::default() };
        let p = ForecastParams { order: Some(o), exog: vec!["x".into()], ..params(ForecastMethod::Arima) };
        let r = forecast(&t, &p, &RunContext::default()).unwrap();
        assert!(r.metric("rmse").unwrap() < 1.0);
        assert!(r.assumptions.iter().any(|a| a.key == "future_exog"));
        assert!(forecast(&t, &ForecastParams { holdout: Some(100), ..params(ForecastMethod::Ets) }, &RunContext::default()).is_err());
    }

    #[test]
    fn accuracy_measures() {
        let a = accuracy(&[100.0, 200.0], &[110.0, 180.0]);
        assert!((a.mae - 15.0).abs() < 1e-12 && (a.rmse - 250f64.sqrt()).abs() < 1e-12);
        assert!((a.mape - 0.1).abs() < 1e-12 && (a.smape - (20.0 / 210.0 + 40.0 / 380.0) / 2.0).abs() < 1e-12);
    }

    #[test]
    fn axis_and_gaps() {
        let x = [epoch_ms(2023, 11, 30), epoch_ms(2023, 12, 31), epoch_ms(2024, 1, 31)].map(|v| v as f64);
        assert_eq!(future_axis(&x, AxisKind::Time, 2), [epoch_ms(2024, 2, 29) as f64, epoch_ms(2024, 3, 31) as f64]);
        assert_eq!(future_axis(&[1.0, 2.0, 3.0], AxisKind::Value, 2), [4.0, 5.0]);
        let mut v = [f64::NAN, 1.0, f64::NAN, 3.0, f64::NAN];
        interpolate(&mut v);
        assert_eq!(v, [1.0, 1.0, 2.0, 3.0, 3.0]);
        let t = Table::new(vec![Column::numeric("t", (0..20).rev().map(|i| (i / 2) as f64).collect()), Column::numeric("y", (0..20).map(f64::from).collect())]);
        let s = load(&t, Some(&"t".to_string()), "y", &[]).unwrap();
        assert_eq!((s.x.len(), s.y[0], s.notes.len()), (10, 37.0, 1));
    }

    #[test]
    fn garch_flags_prices() {
        let mut r = seeded_rng(3, 0);
        let (mut price, mut h) = (100.0, 1e-4f64);
        let v: Vec<f64> = (0..3_000)
            .map(|_| {
                let e = h.sqrt() * stataxis_stats::dist::norm_quantile(open_uniform(&mut r));
                h = 1e-5 + 0.1 * e * e + 0.8 * h;
                price *= e.exp();
                price
            })
            .collect();
        let t = Table::new(vec![Column::numeric("p", v)]);
        let p = GarchParams { time: None, value: "p".into(), transform: ReturnsTransform::None, horizon: 5, periods_per_year: 252.0 };
        let a = volatility(&t, &p, &RunContext::default()).unwrap();
        assert!(a.assumptions.iter().any(|a| a.key == "returns" && a.action.is_some()));
        let b = volatility(&t, &GarchParams { transform: ReturnsTransform::Log, ..p }, &RunContext::default()).unwrap();
        let sd = 0.01 * 252f64.sqrt();
        assert!((b.metric("long_run_vol").unwrap() / sd - 1.0).abs() < 0.15, "{:?}", b.metrics);
    }
}
