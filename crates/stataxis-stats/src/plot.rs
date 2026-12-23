//! Free chart builder: the columns of a table drawn as any kind of chart.

use crate::correlation::pearson;
use crate::descriptive::{box_group, histogram, mean, median, std_dev};
use crate::pivot::{groups, kept, source, Field, Grouping, Order, Pick, Stat};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use stataxis_core::format::{auto, num, pct};
use stataxis_core::{t, tf};
use stataxis_core::{AnalysisResult, Area, AxisKind, BarSeries, Cell, Chart, ChartData, ColumnData, LineSeries, Marker, Metric, Module, NumberFormat as Nf, PointSet, Result, ResultTable, RunContext, StatError, Table};

/// Categories drawn at most; the rest stay in the table.
const CATEGORIES: usize = 80;
const SLICES: usize = 6;
const PARETO: usize = 30;
const GROUPS: usize = 12;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PlotKind {
    #[default]
    Bar,
    Line,
    Area,
    Scatter,
    Bubble,
    Pie,
    Pareto,
    Box,
    Histogram,
    /// Matriz de dispersión.
    Matrix,
}

/// Columna que se representa.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
pub struct Measure {
    pub column: String,
    /// Cómo se resumen las filas de cada categoría.
    #[serde(default)]
    pub stat: Stat,
    /// Usa el eje de la derecha (barras, líneas y áreas).
    #[serde(default)]
    pub secondary: bool,
    /// Se dibuja como línea dentro de un gráfico de barras.
    #[serde(default)]
    pub line: bool,
}

/// Gráfico libre.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
pub struct PlotParams {
    pub kind: PlotKind,
    /// Eje horizontal o categorías. En el histograma, la columna que se reparte en intervalos.
    #[serde(default)]
    pub x: Option<Field>,
    /// Valores. Sin ninguno se cuentan las filas.
    #[serde(default)]
    pub y: Vec<Measure>,
    /// Columna que da color a las series.
    #[serde(default)]
    pub group: Option<String>,
    /// Tamaño de las burbujas.
    #[serde(default)]
    pub size: Option<String>,
    /// Nombre de cada punto.
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub stacked: bool,
    #[serde(default)]
    pub horizontal: bool,
    /// Añade la recta de tendencia a la dispersión.
    #[serde(default)]
    pub trend: bool,
    /// Número de intervalos del histograma.
    #[serde(default)]
    pub bins: Option<usize>,
    #[serde(default)]
    pub order: Order,
    #[serde(default)]
    pub filters: Vec<Pick>,
    /// Título propio.
    #[serde(default)]
    pub title: Option<String>,
}

pub fn plot(table: &Table, p: &PlotParams, ctx: &RunContext) -> Result<AnalysisResult> {
    let keep = kept(table, &p.filters)?;
    let rows: Vec<u32> = (0..keep.len()).filter(|i| keep[*i]).map(|i| i as u32).collect();
    let mut r = AnalysisResult::new(Module::Data, t!("Gráfico"));
    r.metrics.push(Metric::new("rows", t!("Filas incluidas"), rows.len() as f64).format(Nf::Integer));
    match p.kind {
        PlotKind::Bar | PlotKind::Line | PlotKind::Area | PlotKind::Pie | PlotKind::Pareto => summarised(table, p, &rows, &mut r)?,
        PlotKind::Scatter | PlotKind::Bubble => scatter(table, p, &rows, &mut r)?,
        PlotKind::Box => boxes(table, p, &rows, &mut r)?,
        PlotKind::Histogram => histograms(table, p, &rows, &mut r)?,
        PlotKind::Matrix => matrix(table, p, &rows, &mut r)?,
    }
    ctx.check()?;
    let own = p.title.as_deref().map(str::trim).filter(|t| !t.is_empty());
    if let (Some(own), Some(c)) = (own, r.charts.first_mut()) {
        c.title = own.into();
    }
    if let Some(c) = r.charts.first() {
        r.subtitle.clone_from(&c.title);
    }
    Ok(r)
}

fn need<'a>(x: &'a Option<Field>, what: &str) -> Result<&'a Field> {
    x.as_ref().filter(|x| !x.column.is_empty()).ok_or_else(|| StatError::invalid(what))
}

/// Groups that give the colour, limited so that they can be told apart.
fn colours(table: &Table, group: &Option<String>, rows: &[u32]) -> Result<Option<(Vec<Option<usize>>, Vec<String>)>> {
    let Some(g) = group.as_ref().filter(|g| !g.is_empty()) else { return Ok(None) };
    let f = table.factor(g)?;
    let mut used = vec![false; f.levels.len()];
    rows.iter().filter_map(|r| f.codes[*r as usize]).for_each(|c| used[c] = true);
    let index: Vec<Option<usize>> = used.iter().scan(0, |n, u| Some(u.then(|| { *n += 1; *n - 1 }))).collect();
    let levels: Vec<String> = f.levels.iter().zip(&used).filter(|x| *x.1).map(|x| x.0.clone()).collect();
    if levels.len() > GROUPS {
        return Err(StatError::invalid(tf!("«{}» tiene {} valores: para dar color no puede tener más de {}.", g, levels.len(), GROUPS)));
    }
    Ok(Some((f.codes.iter().map(|c| c.and_then(|c| index[c])).collect(), levels)))
}

struct Series {
    name: String,
    values: Vec<f64>,
    secondary: bool,
    line: bool,
    counts: bool,
}

/// Charts of one statistic per category.
fn summarised(table: &Table, p: &PlotParams, rows: &[u32], r: &mut AnalysisResult) -> Result<()> {
    let x = need(&p.x, t!("Elige la columna del eje horizontal."))?;
    let whole = matches!(p.kind, PlotKind::Pie | PlotKind::Pareto);
    // Without values, the rows are counted.
    let measures = if p.y.is_empty() { vec![Measure { column: x.column.clone(), stat: Stat::Count, ..Measure::default() }] } else { p.y.clone() };
    if whole && (measures.len() > 1 || !matches!(measures[0].stat, Stat::Sum | Stat::Count)) {
        return Err(StatError::invalid(t!("Este gráfico reparte un total: elige un solo valor, con la suma o el recuento.")));
    }
    let g = groups(table, x)?;
    let mut members: Vec<Vec<u32>> = vec![Vec::new(); g.labels.len()];
    rows.iter().for_each(|r| members[g.codes[*r as usize]].push(*r));
    let tint = if whole { None } else { colours(table, &p.group, rows)? };
    if tint.is_some() && measures.iter().filter(|m| !m.secondary && !m.line).count() != 1 {
        return Err(StatError::invalid(t!("Para dar color por una columna deja un solo valor en el eje izquierdo.")));
    }
    let mut series: Vec<Series> = Vec::new();
    for m in &measures {
        let s = source(table, &m.column, m.stat)?;
        let counted = p.y.is_empty();
        let name = if counted { t!("Recuento").to_string() } else { m.stat.of(&m.column) };
        let secondary = m.secondary && !whole && !p.horizontal;
        let line = m.line || secondary;
        // Rows are counted even when the column of the categories is empty.
        let value = |rows: &[u32]| if counted { rows.len() as f64 } else if rows.is_empty() { f64::NAN } else { s.stat(rows, m.stat) };
        let counts = matches!(m.stat, Stat::Count | Stat::Unique);
        match &tint {
            Some((codes, levels)) if !line => {
                for (k, l) in levels.iter().enumerate() {
                    let values = members.iter().map(|v| value(&v.iter().copied().filter(|r| codes[*r as usize] == Some(k)).collect::<Vec<_>>())).collect();
                    series.push(Series { name: l.clone(), values, secondary, line, counts });
                }
            }
            _ => series.push(Series { name, values: members.iter().map(|v| value(v)).collect(), secondary, line, counts }),
        }
    }
    // Position of each category that has rows, in the order of the chart.
    let mut order: Vec<usize> = (0..members.len()).filter(|i| !members[*i].is_empty()).collect();
    let total = |i: usize| { let t: f64 = series.iter().filter(|s| !s.line || series.len() == 1).map(|s| s.values[i]).filter(|v| v.is_finite()).sum(); t };
    match if whole { Order::Descending } else { p.order } {
        Order::Label => {}
        Order::Descending => order.sort_by(|a, b| total(*b).total_cmp(&total(*a))),
        Order::Ascending => order.sort_by(|a, b| total(*a).total_cmp(&total(*b))),
    }
    if order.is_empty() {
        return Err(StatError::invalid(t!("No hay filas que representar.")));
    }

    let format = |s: &Series| if s.counts { Nf::Integer } else { Nf::Auto };
    let mut heads: Vec<(&str, Nf)> = vec![(x.column.as_str(), Nf::Auto)];
    heads.extend(series.iter().map(|s| (s.name.as_str(), format(s))));
    let main = if p.y.is_empty() { t!("Recuento").to_string() } else { measures.iter().filter(|m| !m.secondary || p.horizontal || whole).map(|m| m.stat.of(&m.column)).collect::<Vec<_>>().join(", ") };
    let main = if main.is_empty() { series[0].name.clone() } else { main };
    let title = tf!("{} por {}", main, x.column);
    if whole {
        return shares(p, &x.column, &g.labels, &order, &series[0], &title, r);
    }
    let mut t = ResultTable::new("data", &title, &heads);
    for i in &order {
        t.push(std::iter::once(Cell::from(g.labels[*i].as_str())).chain(series.iter().map(|s| Cell::from(s.values[*i]))).collect());
    }
    r.tables.push(t);

    let right: Vec<&str> = series.iter().filter(|s| s.secondary).map(|s| s.name.as_str()).collect();
    // On numbers and dates the lines keep the real distances between them.
    let position: Option<(Vec<f64>, AxisKind)> = match (&table.column(&x.column)?.data, x.group, p.kind) {
        (_, _, PlotKind::Bar) => None,
        (ColumnData::Numeric(v), Grouping::None, _) => Some((members.iter().map(|m| m.first().map_or(f64::NAN, |r| v[*r as usize])).collect(), AxisKind::Value)),
        (ColumnData::Datetime(v), Grouping::None, _) => Some((members.iter().map(|m| m.first().and_then(|r| v[*r as usize]).map_or(f64::NAN, |d| d as f64)).collect(), AxisKind::Time)),
        _ => None,
    };
    let fill = |s: &Series| match (p.kind, p.stacked) {
        (PlotKind::Area, _) if s.secondary => Area::None,
        (PlotKind::Area, true) => Area::Stacked,
        (PlotKind::Area, false) => Area::Filled,
        _ => Area::None,
    };
    let data = if let Some((at, x_axis)) = position {
        order.retain(|i| at[*i].is_finite());
        let xs: Vec<f64> = order.iter().map(|i| at[*i]).collect();
        let list = series.iter().map(|s| {
            let ys: Vec<f64> = order.iter().map(|i| s.values[*i]).collect();
            // Stacked areas share their points, so none of them can be thinned out.
            let mut l = if fill(s) == Area::Stacked { LineSeries { name: s.name.clone(), x: xs.clone(), y: ys, ..LineSeries::default() } } else { LineSeries::new(&s.name, &xs, &ys) };
            l.area = fill(s);
            l.secondary = s.secondary;
            l
        });
        ChartData::Line { series: list.collect(), bands: vec![], points: vec![], markers: vec![], x_axis }
    } else {
        if order.len() > CATEGORIES {
            r.interpretation.push(tf!("El gráfico muestra las {} primeras categorías de {}; la tabla las contiene todas.", CATEGORIES, order.len()));
            order.truncate(CATEGORIES);
        }
        let as_bars = |s: &Series| p.kind == PlotKind::Bar && !(s.line && !p.horizontal);
        let of = |s: &Series| BarSeries { name: s.name.clone(), values: order.iter().map(|i| s.values[*i]).collect(), area: fill(s), secondary: s.secondary };
        ChartData::Bar {
            categories: order.iter().map(|i| g.labels[*i].clone()).collect(),
            series: series.iter().filter(|s| as_bars(s)).map(of).collect(),
            horizontal: p.horizontal && p.kind == PlotKind::Bar,
            stacked: p.stacked,
            markers: vec![],
            lines: series.iter().filter(|s| !as_bars(s)).map(of).collect(),
        }
    };
    let flat = matches!(data, ChartData::Bar { horizontal: true, .. });
    let mut c = Chart::new("chart", title, data).labels(if flat { &main } else { &x.column }, if flat { &x.column } else { &main });
    c.y2_label = right.join(", ");
    r.charts.push(c);
    let first = &series[0];
    let of = || order.iter().filter(|i| first.values[**i].is_finite());
    if let (Some(hi), Some(lo)) = (of().max_by(|a, b| first.values[**a].total_cmp(&first.values[**b])), of().min_by(|a, b| first.values[**a].total_cmp(&first.values[**b]))) {
        if hi != lo {
            r.interpretation.push(tf!("{}: el mayor es «{}» ({}) y el menor «{}» ({}).", first.name, g.labels[*hi], auto(first.values[*hi]), g.labels[*lo], auto(first.values[*lo])));
        }
    }
    Ok(())
}

/// Parts of a total, as slices or as a Pareto chart.
fn shares(p: &PlotParams, column: &str, labels: &[String], order: &[usize], s: &Series, title: &str, r: &mut AnalysisResult) -> Result<()> {
    let list: Vec<(String, f64)> = order.iter().map(|i| (labels[*i].clone(), s.values[*i])).filter(|v| v.1.is_finite()).collect();
    let total: f64 = list.iter().map(|v| v.1).sum();
    if total <= 0.0 || list.iter().any(|v| v.1 < 0.0) {
        return Err(StatError::invalid(t!("Las partes de un total no pueden ser negativas ni sumar cero.")));
    }
    let mut t = ResultTable::new("data", title, &[(column, Nf::Auto), (s.name.as_str(), if s.counts { Nf::Integer } else { Nf::Auto }), (t!("% del total"), Nf::Percent), (t!("% acumulado"), Nf::Percent)]);
    let mut acc = 0.0;
    let mut most = 0;
    for (l, v) in &list {
        if acc < 0.8 * total * (1.0 - 1e-12) {
            most += 1;
        }
        acc += v;
        t.push(vec![l.as_str().into(), (*v).into(), (v / total).into(), (acc / total).into()]);
    }
    r.tables.push(t);
    let room = if p.kind == PlotKind::Pie { SLICES } else { PARETO };
    let mut shown = list.clone();
    if list.len() > room {
        // Small parts are put together so that the chart can be read.
        let rest: f64 = list[room - 1..].iter().map(|v| v.1).sum();
        shown.truncate(room - 1);
        shown.push((tf!("Otros ({})", list.len() - room + 1), rest));
    }
    let share = list[..most].iter().map(|v| v.1).sum::<f64>() / total;
    if list.len() > 1 {
        r.interpretation.push(tf!("«{}» es la mayor parte, con el {} del total.", list[0].0, pct(list[0].1 / total, 1)));
        r.interpretation.push(tf!("{} de las {} categorías reúnen el {} del total.", most, list.len(), pct(share, 1)));
    }
    let categories: Vec<String> = shown.iter().map(|v| v.0.clone()).collect();
    let values: Vec<f64> = shown.iter().map(|v| v.1).collect();
    let mut c = if p.kind == PlotKind::Pie {
        Chart::new("chart", title, ChartData::Pie { categories, values })
    } else {
        let mut acc = 0.0;
        let cumulative = values.iter().map(|v| { acc += v; 100.0 * acc / total }).collect();
        let line = BarSeries { name: t!("% acumulado").into(), values: cumulative, secondary: true, area: Area::None };
        Chart::new("chart", title, ChartData::Bar { categories, series: vec![BarSeries::new(&s.name, values)], horizontal: false, stacked: false, markers: vec![], lines: vec![line] }).labels(column, &s.name)
    };
    if p.kind == PlotKind::Pareto {
        c.y2_label = t!("% acumulado").into();
    }
    r.charts.push(c);
    Ok(())
}

fn scatter(table: &Table, p: &PlotParams, rows: &[u32], r: &mut AnalysisResult) -> Result<()> {
    let x = need(&p.x, t!("Elige la columna del eje horizontal."))?;
    let xs = table.numeric(&x.column)?;
    if p.y.is_empty() {
        return Err(StatError::invalid(t!("Elige al menos una columna para el eje vertical.")));
    }
    let bubble = p.kind == PlotKind::Bubble;
    let size = match (&p.size, bubble) {
        (Some(s), true) if !s.is_empty() => Some((s, table.numeric(s)?)),
        (_, true) => return Err(StatError::invalid(t!("Elige la columna que da tamaño a las burbujas."))),
        _ => None,
    };
    let tint = colours(table, &p.group, rows)?;
    if tint.is_some() && p.y.len() > 1 {
        return Err(StatError::invalid(t!("Para dar color por una columna deja un solo valor en el eje vertical.")));
    }
    let names = p.label.as_ref().filter(|l| !l.is_empty()).map(|l| table.factor(l)).transpose()?;
    let (mut points, mut lines) = (Vec::new(), Vec::new());
    let mut t = ResultTable::new("fit", t!("Relación entre las columnas"), &[(t!("Serie"), Nf::Auto), ("n", Nf::Integer), (t!("Correlación"), Nf::Auto), (t!("Ordenada en el origen"), Nf::Auto), (t!("Pendiente"), Nf::Auto), ("R²", Nf::Percent)]);
    let (mut missing, mut negative) = (0, 0);
    for m in &p.y {
        let ys = table.numeric(&m.column)?;
        let sets: Vec<(String, Option<usize>)> = match &tint {
            Some((_, levels)) => levels.iter().cloned().enumerate().map(|(i, l)| (l, Some(i))).collect(),
            None => vec![(m.column.clone(), None)],
        };
        for (name, code) in sets {
            let (mut px, mut py, mut ps, mut labels) = (vec![], vec![], vec![], vec![]);
            for i in rows.iter().map(|r| *r as usize) {
                if code.is_some_and(|c| tint.as_ref().is_some_and(|t| t.0[i] != Some(c))) {
                    continue;
                }
                let s = size.map_or(0.0, |s| s.1[i]);
                if !(xs[i].is_finite() && ys[i].is_finite() && s.is_finite()) {
                    missing += 1;
                    continue;
                }
                if s < 0.0 {
                    negative += 1;
                    continue;
                }
                px.push(xs[i]);
                py.push(ys[i]);
                ps.push(s);
                if let Some(n) = &names {
                    labels.push(n.codes[i].map_or(String::new(), |c| n.levels[c].clone()));
                }
            }
            if px.is_empty() {
                continue;
            }
            let c = if px.len() > 2 { pearson(&px, &py) } else { f64::NAN };
            let (mx, my) = (mean(&px), mean(&py));
            let slope = c * std_dev(&py) / std_dev(&px);
            let origin = my - slope * mx;
            t.push(vec![name.as_str().into(), (px.len() as f64).into(), c.into(), origin.into(), slope.into(), (c * c).into()]);
            if p.trend && slope.is_finite() {
                let (lo, hi) = px.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |a, v| (a.0.min(*v), a.1.max(*v)));
                lines.push(LineSeries::new(&tf!("Tendencia de {}", name), &[lo, hi], &[origin + slope * lo, origin + slope * hi]));
                r.interpretation.push(tf!("{}: por cada unidad más de «{}», la recta cambia {}; explica el {} de la variación.", name, x.column, auto(slope), pct(c * c, 1)));
            }
            points.push(PointSet::sized(&name, &px, &py, if bubble { &ps } else { &[] }).labelled(labels));
        }
    }
    if points.is_empty() {
        return Err(StatError::invalid(t!("No hay filas que representar.")));
    }
    if missing > 0 {
        r.interpretation.push(tf!("Se han omitido {} puntos con algún valor vacío.", missing));
    }
    if negative > 0 {
        r.interpretation.push(tf!("Se han omitido {} burbujas de tamaño negativo.", negative));
    }
    r.tables.push(t);
    let y = p.y.iter().map(|m| m.column.as_str()).collect::<Vec<_>>().join(", ");
    let title = match size {
        Some((s, _)) => tf!("{} frente a {}, con tamaño según {}", y, x.column, s),
        None => tf!("{} frente a {}", y, x.column),
    };
    r.charts.push(Chart::new("chart", title, ChartData::Scatter { points, lines, bands: vec![], markers: vec![], vectors: vec![] }).labels(&x.column, &y));
    Ok(())
}

fn boxes(table: &Table, p: &PlotParams, rows: &[u32], r: &mut AnalysisResult) -> Result<()> {
    if p.y.is_empty() {
        return Err(StatError::invalid(t!("Elige al menos una columna para el eje vertical.")));
    }
    let x = p.x.as_ref().filter(|x| !x.column.is_empty());
    if x.is_some() && p.y.len() > 1 {
        return Err(StatError::invalid(t!("Con categorías, deja una sola columna en el eje vertical.")));
    }
    let mut list: Vec<(String, Vec<f64>)> = Vec::new();
    if let Some(x) = x {
        let (g, y) = (groups(table, x)?, table.numeric(&p.y[0].column)?);
        list = g.labels.iter().map(|l| (l.clone(), Vec::new())).collect();
        rows.iter().map(|r| *r as usize).filter(|i| y[*i].is_finite()).for_each(|i| list[g.codes[i]].1.push(y[i]));
    } else {
        for m in &p.y {
            let y = table.numeric(&m.column)?;
            list.push((m.column.clone(), rows.iter().map(|r| y[*r as usize]).filter(|v| v.is_finite()).collect()));
        }
    }
    list.retain(|g| !g.1.is_empty());
    if list.is_empty() || list.len() > 40 {
        return Err(StatError::invalid(tf!("Se necesitan entre 1 y 40 cajas, y hay {}.", list.len())));
    }
    let y = p.y.iter().map(|m| m.column.as_str()).collect::<Vec<_>>().join(", ");
    let title = x.map_or_else(|| y.clone(), |x| tf!("{} por {}", y, x.column));
    let mut t = ResultTable::new("data", &title, &[(x.map_or(t!("Columna"), |x| x.column.as_str()), Nf::Auto), ("n", Nf::Integer), (t!("Mínimo"), Nf::Auto), ("Q1", Nf::Auto), (t!("Mediana"), Nf::Auto), ("Q3", Nf::Auto), (t!("Máximo"), Nf::Auto), (t!("Media"), Nf::Auto), (t!("Atípicos"), Nf::Integer)]);
    let boxed: Vec<_> = list.iter().map(|(n, v)| box_group(n, v)).collect();
    for ((n, v), b) in list.iter().zip(&boxed) {
        let (lo, hi) = v.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |a, x| (a.0.min(*x), a.1.max(*x)));
        let out = crate::descriptive::iqr_outliers(v);
        t.push(vec![n.as_str().into(), (v.len() as f64).into(), lo.into(), b.q1.into(), median(v).into(), b.q3.into(), hi.into(), mean(v).into(), (out as f64).into()]);
    }
    r.tables.push(t);
    if let (true, Some(hi), Some(lo)) = (boxed.len() > 1, boxed.iter().max_by(|a, b| a.median.total_cmp(&b.median)), boxed.iter().min_by(|a, b| a.median.total_cmp(&b.median))) {
        r.interpretation.push(tf!("La mediana más alta es la de «{}» ({}) y la más baja la de «{}» ({}).", hi.name, auto(hi.median), lo.name, auto(lo.median)));
    }
    r.charts.push(Chart::new("chart", title, ChartData::Box { groups: boxed }).labels(x.map_or("", |x| x.column.as_str()), if p.y.len() == 1 { &y } else { "" }));
    Ok(())
}

fn histograms(table: &Table, p: &PlotParams, rows: &[u32], r: &mut AnalysisResult) -> Result<()> {
    let column = &need(&p.x, t!("Elige la columna del histograma."))?.column;
    let x = table.numeric(column)?;
    if p.bins.is_some_and(|b| !(2..=200).contains(&b)) {
        return Err(StatError::invalid(t!("El número de intervalos debe estar entre 2 y 200.")));
    }
    let of = |keep: &dyn Fn(usize) -> bool| -> Vec<f64> { rows.iter().map(|r| *r as usize).filter(|i| keep(*i) && x[*i].is_finite()).map(|i| x[i]).collect() };
    let all = of(&|_| true);
    if all.is_empty() {
        return Err(StatError::invalid(t!("No hay filas que representar.")));
    }
    let (edges, _) = histogram(&all, p.bins);
    let last = edges.len() - 2;
    // Groups share the intervals so that they can be compared.
    let count = |v: &[f64]| {
        let mut c = vec![0.0; last + 1];
        v.iter().for_each(|x| c[edges.partition_point(|e| e <= x).saturating_sub(1).min(last)] += 1.0);
        c
    };
    let sets: Vec<(String, Vec<f64>)> = match colours(table, &p.group, rows)? {
        Some((codes, levels)) => levels.iter().enumerate().map(|(k, l)| (l.clone(), of(&|i| codes[i] == Some(k)))).filter(|s| !s.1.is_empty()).collect(),
        None => vec![(t!("Frecuencia").into(), all)],
    };
    let mut heads: Vec<(&str, Nf)> = vec![(t!("Intervalo"), Nf::Auto)];
    heads.extend(sets.iter().map(|s| (s.0.as_str(), Nf::Integer)));
    let title = tf!("Histograma de {}", column);
    let mut t = ResultTable::new("data", &title, &heads);
    let counts: Vec<Vec<f64>> = sets.iter().map(|s| count(&s.1)).collect();
    for (i, e) in edges.windows(2).enumerate() {
        t.push(std::iter::once(Cell::from(tf!("{} a {}", auto(e[0]), auto(e[1])))).chain(counts.iter().map(|c| Cell::from(c[i]))).collect());
    }
    r.tables.push(t);
    for (k, ((name, v), c)) in sets.iter().zip(counts).enumerate() {
        let one = sets.len() == 1;
        let mid = mean(v);
        r.interpretation.push(if one { tf!("Media {}, mediana {} y desviación {}.", auto(mid), auto(median(v)), auto(std_dev(v))) } else { tf!("{}: media {}, mediana {} y desviación {}.", name, auto(mid), auto(median(v)), auto(std_dev(v))) });
        let title = if one { title.clone() } else { format!("{title} · {name}") };
        let data = ChartData::Histogram { edges: edges.clone(), counts: c, lines: vec![], markers: vec![Marker::x(mid, t!("Media"))] };
        r.charts.push(Chart::new(&if k == 0 { "chart".to_string() } else { format!("chart:{k}") }, title, data).labels(column, t!("Frecuencia")));
    }
    Ok(())
}

fn matrix(table: &Table, p: &PlotParams, rows: &[u32], r: &mut AnalysisResult) -> Result<()> {
    let names: Vec<String> = p.y.iter().map(|m| m.column.clone()).collect();
    if !(2..=8).contains(&names.len()) {
        return Err(StatError::invalid(t!("La matriz de dispersión necesita entre 2 y 8 columnas numéricas.")));
    }
    let cols: Vec<&[f64]> = names.iter().map(|n| table.numeric(n)).collect::<Result<_>>()?;
    let tint = colours(table, &p.group, rows)?;
    let whole: Vec<usize> = rows.iter().map(|r| *r as usize).filter(|i| cols.iter().all(|c| c[*i].is_finite())).collect();
    if whole.len() < 3 {
        return Err(StatError::invalid(t!("Se necesitan al menos 3 filas sin valores vacíos.")));
    }
    let full: Vec<Vec<f64>> = cols.iter().map(|c| whole.iter().map(|i| c[*i]).collect()).collect();
    let heads: Vec<(&str, Nf)> = std::iter::once(("", Nf::Auto)).chain(names.iter().map(|n| (n.as_str(), Nf::Auto))).collect();
    let mut t = ResultTable::new("data", t!("Correlaciones"), &heads);
    let mut best = (0, 1, 0.0f64);
    let mut correlations = vec![vec![1.0; names.len()]; names.len()];
    for i in 0..names.len() {
        for j in 0..names.len() {
            if i != j {
                correlations[i][j] = pearson(&full[i], &full[j]);
            }
            if i < j && correlations[i][j].abs() > best.2.abs() {
                best = (i, j, correlations[i][j]);
            }
        }
        t.push(std::iter::once(Cell::from(names[i].as_str())).chain(correlations[i].iter().map(|c| Cell::from(*c))).collect());
    }
    r.tables.push(t);
    r.interpretation.push(tf!("La relación lineal más fuerte es la de «{}» y «{}» (r = {}).", names[best.0], names[best.1], num(best.2, 3)));
    // Enough points to see the shape in cells this small.
    let step = whole.len().div_ceil(400).max(1);
    let pick: Vec<usize> = (0..whole.len()).step_by(step).collect();
    let columns = full.iter().map(|c| pick.iter().map(|i| c[*i]).collect()).collect();
    let (codes, groups) = tint.map_or((vec![], vec![]), |(c, l)| (pick.iter().map(|i| c[whole[*i]].unwrap_or(l.len())).collect(), l));
    r.charts.push(Chart::new("chart", t!("Matriz de dispersión"), ChartData::Matrix { names, columns, correlations, groups, codes }));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use stataxis_core::Column;

    fn table() -> Table {
        Table::new(vec![
            Column::text("c", &[Some("a"), Some("b"), Some("a"), Some("c"), Some("b"), Some("c")]),
            Column::text("g", &[Some("u"), Some("u"), Some("v"), Some("v"), Some("v"), Some("u")]),
            Column::numeric("x", vec![1.0, 2.0, 3.0, 4.0, 5.0, 6.0]),
            Column::numeric("y", vec![2.0, 4.0, 6.0, 8.0, 10.0, f64::NAN]),
        ])
    }
    fn field(c: &str) -> Option<Field> {
        Some(Field { column: c.into(), ..Field::default() })
    }
    fn y(c: &str, stat: Stat) -> Measure {
        Measure { column: c.into(), stat, ..Measure::default() }
    }
    fn run(p: PlotParams) -> Result<AnalysisResult> {
        plot(&table(), &p, &RunContext::new(1))
    }

    #[test]
    fn bars_with_colour_and_a_second_axis() {
        let line = Measure { secondary: true, ..y("x", Stat::Mean) };
        let r = run(PlotParams { x: field("c"), y: vec![y("y", Stat::Sum), line], group: Some("g".into()), stacked: true, ..Default::default() }).unwrap();
        let ChartData::Bar { categories, series, lines, stacked, .. } = &r.charts[0].data else { panic!() };
        assert_eq!((categories.join(""), *stacked, series.len(), lines.len()), ("abc".into(), true, 2, 1));
        assert_eq!((series[0].values[0], series[1].values[2], lines[0].values.clone()), (2.0, 8.0, vec![2.0, 3.5, 5.0]));
        assert!(lines[0].secondary && !r.charts[0].y2_label.is_empty());
        // Without values the rows are counted, also those with nothing to add.
        let r = run(PlotParams { x: field("c"), ..Default::default() }).unwrap();
        assert_eq!(r.tables[0].rows[2][1].as_f64(), Some(2.0));
    }

    #[test]
    fn lines_keep_numeric_distances_and_areas_stack() {
        let r = run(PlotParams { kind: PlotKind::Area, x: field("x"), y: vec![y("y", Stat::Sum)], stacked: true, ..Default::default() }).unwrap();
        let ChartData::Line { series, .. } = &r.charts[0].data else { panic!() };
        assert_eq!((series[0].x[5], series[0].area), (6.0, Area::Stacked));
    }

    #[test]
    fn pareto_accumulates_and_pies_need_a_total() {
        let r = run(PlotParams { kind: PlotKind::Pareto, x: field("c"), y: vec![y("y", Stat::Sum)], ..Default::default() }).unwrap();
        let ChartData::Bar { categories, lines, .. } = &r.charts[0].data else { panic!() };
        // b = 14, a = 8, c = 8.
        assert_eq!((categories[0].as_str(), lines[0].values[2]), ("b", 100.0));
        assert!((lines[0].values[0] - 1400.0 / 30.0).abs() < 1e-12);
        assert!(run(PlotParams { kind: PlotKind::Pie, x: field("c"), y: vec![y("y", Stat::Mean)], ..Default::default() }).is_err());
        let r = run(PlotParams { kind: PlotKind::Pie, x: field("x"), ..Default::default() }).unwrap();
        assert!(matches!(&r.charts[0].data, ChartData::Pie { values, .. } if values.len() == 6));
    }

    #[test]
    fn points_trends_and_matrix() {
        let r = run(PlotParams { kind: PlotKind::Bubble, x: field("x"), y: vec![y("y", Stat::Sum)], size: Some("x".into()), trend: true, label: Some("c".into()), ..Default::default() }).unwrap();
        let ChartData::Scatter { points, lines, .. } = &r.charts[0].data else { panic!() };
        assert_eq!((points[0].sizes.len(), points[0].labels[3].as_str(), lines[0].y.clone()), (5, "c", vec![2.0, 10.0]));
        let r = run(PlotParams { kind: PlotKind::Matrix, y: vec![y("x", Stat::Sum), y("y", Stat::Sum)], ..Default::default() }).unwrap();
        assert!(matches!(&r.charts[0].data, ChartData::Matrix { correlations, .. } if (correlations[0][1] - 1.0).abs() < 1e-12));
    }

    #[test]
    fn boxes_and_histograms() {
        let r = run(PlotParams { kind: PlotKind::Box, x: field("g"), y: vec![y("y", Stat::Sum)], ..Default::default() }).unwrap();
        assert_eq!(r.tables[0].rows[1][4].as_f64(), Some(8.0));
        let r = run(PlotParams { kind: PlotKind::Histogram, x: field("x"), bins: Some(5), group: Some("g".into()), ..Default::default() }).unwrap();
        let sum: f64 = r.tables[0].rows.iter().flat_map(|r| r[1..].iter().filter_map(Cell::as_f64)).sum();
        assert_eq!((r.charts.len(), sum), (2, 6.0));
    }
}
