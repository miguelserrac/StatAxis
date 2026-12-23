//! Pivot tables: grouping of any column, statistics, percentages and subtotals.

use crate::descriptive::{mean, median, std_dev};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use stataxis_core::format::{auto, clean, pct};
use stataxis_core::table::iso_date;
use stataxis_core::{t, tf};
use stataxis_core::{AnalysisResult, BarSeries, Cell, Chart, ChartData, ColumnData, Metric, Module, NumberFormat as Nf, Result, ResultTable, RunContext, StatError, Table};
use std::collections::{BTreeMap, HashMap, HashSet};

const MAX_ROWS: usize = 20_000;
const MAX_COLUMNS: usize = 250;

/// Cómo se agrupan los valores de una columna.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Grouping {
    /// Cada valor distinto.
    #[default]
    None,
    Year,
    /// Trimestre de cada año.
    Quarter,
    /// Mes de cada año.
    Month,
    /// Los doce meses, sumando los años.
    MonthName,
    Weekday,
    /// Intervalos de la misma anchura (`width`).
    Bins,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
pub struct Field {
    pub column: String,
    #[serde(default)]
    pub group: Grouping,
    /// Anchura de los intervalos; automática si falta.
    #[serde(default)]
    pub width: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Stat {
    #[default]
    Sum,
    /// Número de valores no vacíos.
    Count,
    /// Número de valores distintos.
    Unique,
    Mean,
    Median,
    /// Desviación típica muestral.
    Std,
    Min,
    Max,
}

impl Stat {
    pub fn label(self) -> &'static str {
        match self {
            Self::Sum => t!("Suma"),
            Self::Count => t!("Recuento"),
            Self::Unique => t!("Únicos"),
            Self::Mean => t!("Media"),
            Self::Median => t!("Mediana"),
            Self::Std => t!("Desviación"),
            Self::Min => t!("Mínimo"),
            Self::Max => t!("Máximo"),
        }
    }

    /// `Suma de importe`.
    pub fn of(self, column: &str) -> String {
        tf!("{} de {}", self.label(), column)
    }

    fn counts(self) -> bool {
        matches!(self, Self::Count | Self::Unique)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Show {
    #[default]
    Value,
    /// Porcentaje del total de la fila.
    RowPercent,
    /// Porcentaje del total de la columna.
    ColumnPercent,
    /// Porcentaje del total general.
    TotalPercent,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Value {
    pub column: String,
    #[serde(default)]
    pub stat: Stat,
    #[serde(default)]
    pub show: Show,
}

/// Valores de una columna que entran en la tabla.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Pick {
    pub column: String,
    pub values: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Order {
    #[default]
    Label,
    /// De mayor a menor según el primer valor.
    Descending,
    Ascending,
}

fn yes() -> bool {
    true
}

/// Tabla dinámica.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PivotParams {
    #[serde(default)]
    pub rows: Vec<Field>,
    #[serde(default)]
    pub columns: Vec<Field>,
    pub values: Vec<Value>,
    #[serde(default)]
    pub filters: Vec<Pick>,
    #[serde(default = "yes")]
    pub subtotals: bool,
    #[serde(default = "yes")]
    pub totals: bool,
    #[serde(default)]
    pub order: Order,
}

/// Group of each row, with the groups in their natural order.
pub struct Groups {
    pub codes: Vec<usize>,
    pub labels: Vec<String>,
}

/// Splits a column; what is missing goes to a last group of its own.
pub fn groups(table: &Table, f: &Field) -> Result<Groups> {
    let column = table.column(&f.column)?;
    let date = |ms: i64| -> (i64, i64) {
        let d = iso_date(ms);
        let mut p = d.splitn(3, '-');
        let mut next = || p.next().and_then(|v| v.parse::<i64>().ok()).unwrap_or(0);
        (next(), next())
    };
    let keyed = |keys: Vec<Option<i64>>, label: &dyn Fn(i64) -> String| {
        let index: BTreeMap<i64, usize> = keys.iter().flatten().copied().collect::<std::collections::BTreeSet<_>>().into_iter().enumerate().map(|(i, k)| (k, i)).collect();
        (keys.iter().map(|k| k.map(|k| index[&k])).collect::<Vec<_>>(), index.keys().map(|k| label(*k)).collect::<Vec<_>>())
    };
    let (codes, mut labels) = match (&column.data, f.group) {
        (_, Grouping::None) => {
            let f = table.factor(&f.column)?;
            (f.codes, f.levels)
        }
        (ColumnData::Numeric(v), Grouping::Bins) => {
            let finite: Vec<f64> = v.iter().copied().filter(|x| x.is_finite()).collect();
            let (lo, hi) = (finite.iter().copied().fold(f64::INFINITY, f64::min), finite.iter().copied().fold(f64::NEG_INFINITY, f64::max));
            let width = match f.width {
                Some(w) if w > 0.0 && w.is_finite() => w,
                Some(_) => return Err(StatError::invalid(t!("La anchura de los intervalos debe ser mayor que cero."))),
                // About ten round intervals.
                None => {
                    let raw = ((hi - lo) / 10.0).max(f64::MIN_POSITIVE);
                    let unit = 10f64.powf(raw.log10().floor());
                    [1.0, 2.0, 2.5, 5.0, 10.0].into_iter().map(|m| m * unit).find(|s| *s >= raw * 0.999).unwrap_or(unit)
                }
            };
            if finite.is_empty() || !((hi - lo) / width).is_finite() || (hi - lo) / width > MAX_ROWS as f64 {
                return Err(StatError::invalid(tf!("No se pueden formar intervalos con «{}»: revisa la anchura.", f.column)));
            }
            keyed(v.iter().map(|x| x.is_finite().then(|| (x / width + 1e-9).floor() as i64)).collect(), &|k| tf!("{} a {}", auto(clean(k as f64 * width)), auto(clean((k + 1) as f64 * width))))
        }
        (ColumnData::Datetime(v), g) if g != Grouping::Bins => {
            let part = |f: &dyn Fn(i64, i64, i64) -> i64| v.iter().map(|d| d.map(|ms| { let (y, m) = date(ms); f(ms, y, m) })).collect::<Vec<_>>();
            match g {
                Grouping::Year => keyed(part(&|_, y, _| y), &|k| k.to_string()),
                Grouping::Quarter => keyed(part(&|_, y, m| y * 4 + (m - 1) / 3), &|k| tf!("{} T{}", k.div_euclid(4), k.rem_euclid(4) + 1)),
                Grouping::Month => keyed(part(&|_, y, m| y * 12 + m - 1), &|k| format!("{}-{:02}", k.div_euclid(12), k.rem_euclid(12) + 1)),
                Grouping::MonthName => keyed(part(&|_, _, m| m), &|k| month(k).into()),
                // 1970-01-01 was a Thursday; weeks start on Monday.
                _ => keyed(part(&|ms, _, _| (ms.div_euclid(86_400_000) + 3).rem_euclid(7)), &|k| weekday(k).into()),
            }
        }
        (_, Grouping::Bins) => return Err(StatError::NotNumeric(f.column.clone())),
        _ => return Err(StatError::invalid(tf!("«{}» no contiene fechas: no se puede agrupar por periodos.", f.column))),
    };
    let missing = labels.len();
    if codes.iter().any(Option::is_none) {
        labels.push(t!("(vacío)").into());
    }
    Ok(Groups { codes: codes.into_iter().map(|c| c.unwrap_or(missing)).collect(), labels })
}

/// Rows that pass every filter; it is an error to keep none.
pub fn kept(table: &Table, filters: &[Pick]) -> Result<Vec<bool>> {
    let mut keep = vec![true; table.n_rows()];
    for f in filters {
        let g = table.factor(&f.column)?;
        let chosen: HashSet<&str> = f.values.iter().map(String::as_str).collect();
        let ok: Vec<bool> = g.levels.iter().map(|l| chosen.contains(l.as_str())).collect();
        for (k, c) in keep.iter_mut().zip(&g.codes) {
            *k &= c.is_some_and(|c| ok[c]);
        }
    }
    if keep.iter().any(|k| *k) { Ok(keep) } else { Err(StatError::invalid(t!("Los filtros no dejan ninguna fila."))) }
}

fn month(k: i64) -> &'static str {
    match k {
        1 => t!("enero"),
        2 => t!("febrero"),
        3 => t!("marzo"),
        4 => t!("abril"),
        5 => t!("mayo"),
        6 => t!("junio"),
        7 => t!("julio"),
        8 => t!("agosto"),
        9 => t!("septiembre"),
        10 => t!("octubre"),
        11 => t!("noviembre"),
        _ => t!("diciembre"),
    }
}

fn weekday(k: i64) -> &'static str {
    match k {
        0 => t!("lunes"),
        1 => t!("martes"),
        2 => t!("miércoles"),
        3 => t!("jueves"),
        4 => t!("viernes"),
        5 => t!("sábado"),
        _ => t!("domingo"),
    }
}

/// A column ready to be summarised.
pub enum Source<'a> {
    Numbers(&'a [f64]),
    /// Texts and dates only admit counts.
    Keys(Vec<Option<usize>>),
}

pub fn source<'a>(table: &'a Table, column: &str, stat: Stat) -> Result<Source<'a>> {
    match &table.column(column)?.data {
        ColumnData::Numeric(v) => Ok(Source::Numbers(v)),
        _ if stat.counts() => Ok(Source::Keys(table.factor(column)?.codes)),
        _ => Err(StatError::NotNumeric(column.into())),
    }
}

impl Source<'_> {
    /// Statistic of some rows; NaN when it does not exist.
    pub fn stat(&self, rows: &[u32], stat: Stat) -> f64 {
        match self {
            Self::Keys(k) => {
                let mut v: Vec<usize> = rows.iter().filter_map(|r| k[*r as usize]).collect();
                if stat == Stat::Unique {
                    v.sort_unstable();
                    v.dedup();
                }
                v.len() as f64
            }
            Self::Numbers(x) => {
                let mut v: Vec<f64> = rows.iter().map(|r| x[*r as usize]).filter(|v| v.is_finite()).collect();
                match stat {
                    Stat::Count => return v.len() as f64,
                    Stat::Unique => {
                        v.sort_by(f64::total_cmp);
                        v.dedup();
                        return v.len() as f64;
                    }
                    _ if v.is_empty() => return f64::NAN,
                    _ => {}
                }
                match stat {
                    Stat::Sum => v.iter().sum(),
                    Stat::Mean => mean(&v),
                    Stat::Median => median(&v),
                    Stat::Std => if v.len() < 2 { f64::NAN } else { std_dev(&v) },
                    Stat::Min => v.iter().copied().fold(f64::INFINITY, f64::min),
                    _ => v.iter().copied().fold(f64::NEG_INFINITY, f64::max),
                }
            }
        }
    }
}

/// Rows of each combination of a prefix of the row groups and a column group.
type Cells = HashMap<(Vec<usize>, Option<usize>), Vec<u32>>;

pub fn pivot(table: &Table, p: &PivotParams, ctx: &RunContext) -> Result<AnalysisResult> {
    if p.values.is_empty() {
        return Err(StatError::invalid(t!("Añade al menos un valor que resumir.")));
    }
    if p.rows.is_empty() && p.columns.is_empty() {
        return Err(StatError::invalid(t!("Añade al menos una columna en filas o en columnas.")));
    }
    if let Some(v) = p.values.iter().find(|v| v.show != Show::Value && !matches!(v.stat, Stat::Sum | Stat::Count)) {
        return Err(StatError::invalid(tf!("Los porcentajes solo tienen sentido con la suma y el recuento, no con «{}».", v.stat.label())));
    }
    let n = table.n_rows();
    let keep = kept(table, &p.filters)?;
    let used = keep.iter().filter(|k| **k).count();
    let rows: Vec<Groups> = p.rows.iter().map(|f| groups(table, f)).collect::<Result<_>>()?;
    let columns: Vec<Groups> = p.columns.iter().map(|f| groups(table, f)).collect::<Result<_>>()?;
    let sources: Vec<Source> = p.values.iter().map(|v| source(table, &v.column, v.stat)).collect::<Result<_>>()?;
    ctx.check()?;

    // Combined column groups, in the order of their fields.
    let mut heads: BTreeMap<Vec<usize>, usize> = BTreeMap::new();
    if !columns.is_empty() {
        for r in (0..n).filter(|r| keep[*r]) {
            heads.entry(columns.iter().map(|g| g.codes[r]).collect()).or_insert(0);
        }
        heads.values_mut().enumerate().for_each(|(i, v)| *v = i);
    }
    if heads.len() * p.values.len() > MAX_COLUMNS {
        return Err(StatError::invalid(tf!("La tabla tendría {} columnas: el máximo son {}. Agrupa o filtra los valores.", heads.len() * p.values.len(), MAX_COLUMNS)));
    }
    let mut cells: Cells = HashMap::new();
    for r in (0..n).filter(|r| keep[*r]) {
        let key: Vec<usize> = rows.iter().map(|g| g.codes[r]).collect();
        let head = (!columns.is_empty()).then(|| heads[&columns.iter().map(|g| g.codes[r]).collect::<Vec<_>>()]);
        for depth in 0..=key.len() {
            // Only the levels that will be shown or used as a base are kept.
            if depth == 0 || depth == key.len() || p.subtotals || p.order != Order::Label {
                cells.entry((key[..depth].to_vec(), None)).or_default().push(r as u32);
                if head.is_some() {
                    cells.entry((key[..depth].to_vec(), head)).or_default().push(r as u32);
                }
            }
        }
    }
    ctx.check()?;
    let raw = |key: &[usize], head: Option<usize>, v: usize| cells.get(&(key.to_vec(), head)).map_or(f64::NAN, |r| sources[v].stat(r, p.values[v].stat));
    let shown = |key: &[usize], head: Option<usize>, v: usize| {
        let x = raw(key, head, v);
        match p.values[v].show {
            Show::Value => x,
            Show::RowPercent => x / raw(key, None, v),
            Show::ColumnPercent => x / raw(&[], head, v),
            Show::TotalPercent => x / raw(&[], None, v),
        }
    };

    let mut keys: Vec<Vec<usize>> = cells.keys().filter(|(k, h)| k.len() == rows.len() && h.is_none()).map(|(k, _)| k.clone()).collect();
    if keys.len() > MAX_ROWS {
        return Err(StatError::invalid(tf!("La tabla tendría {} filas: el máximo son {}. Agrupa o filtra los valores.", keys.len(), MAX_ROWS)));
    }
    if p.order == Order::Label {
        keys.sort();
    } else {
        // Siblings are compared by their own total at every level.
        let total: HashMap<Vec<usize>, f64> = cells.keys().filter(|(_, h)| h.is_none()).map(|(k, _)| (k.clone(), raw(k, None, 0))).collect();
        let sign = if p.order == Order::Descending { -1.0 } else { 1.0 };
        keys.sort_by(|a, b| {
            let at = a.iter().zip(b).position(|(x, y)| x != y).unwrap_or(0);
            if a.is_empty() {
                return std::cmp::Ordering::Equal;
            }
            let of = |k: &[usize]| Some(total[&k[..=at]] * sign).filter(|v| !v.is_nan()).unwrap_or(f64::INFINITY);
            of(a).total_cmp(&of(b)).then(a[at].cmp(&b[at]))
        });
    }

    let format = |v: &Value| match v.show {
        Show::Value if v.stat.counts() => Nf::Integer,
        Show::Value => Nf::Auto,
        _ => Nf::Percent,
    };
    let name = |v: &Value| {
        let base = v.stat.of(&v.column);
        match v.show {
            Show::Value => base,
            Show::RowPercent => tf!("{} (% de la fila)", base),
            Show::ColumnPercent => tf!("{} (% de la columna)", base),
            Show::TotalPercent => tf!("{} (% del total)", base),
        }
    };
    let head_names: Vec<String> = heads.keys().map(|k| k.iter().zip(&columns).map(|(c, g)| g.labels[*c].as_str()).collect::<Vec<_>>().join(" · ")).collect();
    let mut titles: Vec<(String, Nf)> = p.rows.iter().map(|f| (f.column.clone(), Nf::Auto)).collect();
    if titles.is_empty() {
        titles.push((String::new(), Nf::Auto));
    }
    // Which column group and value each column shows.
    let mut layout: Vec<(Option<usize>, usize)> = Vec::new();
    for (h, label) in head_names.iter().enumerate() {
        for (k, v) in p.values.iter().enumerate() {
            titles.push((if p.values.len() == 1 { label.clone() } else { format!("{label} · {}", name(v)) }, format(v)));
            layout.push((Some(h), k));
        }
    }
    if heads.is_empty() || p.totals {
        for (k, v) in p.values.iter().enumerate() {
            let label = if heads.is_empty() { name(v) } else if p.values.len() == 1 { t!("Total").into() } else { tf!("Total · {}", name(v)) };
            titles.push((label, format(v)));
            layout.push((None, k));
        }
    }
    let title = p.values.iter().map(name).collect::<Vec<_>>().join(", ");
    let refs: Vec<(&str, Nf)> = titles.iter().map(|(t, f)| (t.as_str(), *f)).collect();
    let mut out = ResultTable::new("pivot", &title, &refs);
    let line = |key: &[usize], labels: Vec<Cell>| -> Vec<Cell> { labels.into_iter().chain(layout.iter().map(|(h, v)| shown(key, *h, *v).into())).collect() };
    let width = p.rows.len().max(1);
    let label_of = |key: &[usize], d: usize| rows[d].labels[key[d]].as_str();
    for (i, key) in keys.iter().enumerate() {
        let labels: Vec<Cell> = if key.is_empty() { vec![t!("Total").into()] } else { (0..key.len()).map(|d| label_of(key, d).into()).collect() };
        if key.is_empty() {
            out.strong.push(out.rows.len());
        }
        out.push(line(key, labels));
        if p.subtotals {
            // Every group that ends here gets its line, from the inside out.
            for depth in (1..key.len()).rev() {
                let ends = keys.get(i + 1).is_none_or(|next| next[..depth] != key[..depth]);
                if ends {
                    let mut labels: Vec<Cell> = (0..depth).map(|d| label_of(key, d).into()).collect();
                    labels[depth - 1] = tf!("Total {}", label_of(key, depth - 1)).into();
                    labels.resize(width, Cell::Null);
                    out.strong.push(out.rows.len());
                    out.push(line(&key[..depth], labels));
                }
            }
        }
    }
    if p.totals && !p.rows.is_empty() {
        let mut labels = vec![Cell::from(t!("Total general"))];
        labels.resize(width, Cell::Null);
        out.strong.push(out.rows.len());
        out.push(line(&[], labels));
    }

    let mut r = AnalysisResult::new(Module::Data, t!("Tabla dinámica"));
    let by = |f: &[Field]| f.iter().map(|f| f.column.as_str()).collect::<Vec<_>>().join(", ");
    r.subtitle = match (p.rows.is_empty(), p.columns.is_empty()) {
        (false, false) => tf!("{} por {} y {}", title, by(&p.rows), by(&p.columns)),
        (false, true) => tf!("{} por {}", title, by(&p.rows)),
        _ => tf!("{} por {}", title, by(&p.columns)),
    };
    r.metrics.push(Metric::new("rows", t!("Filas incluidas"), used as f64).format(Nf::Integer));
    for (k, v) in p.values.iter().enumerate().take(4) {
        let f = if v.stat.counts() { Nf::Integer } else { Nf::Auto };
        r.metrics.push(Metric::new(&format!("total:{k}"), &v.stat.of(&v.column), raw(&[], None, k)).format(f));
    }
    describe(p, &rows, &keys, &raw, &mut r);
    let main = &p.values[0];
    let top: Vec<&Vec<usize>> = keys.iter().take(40).collect();
    let categories: Vec<String> = if rows.is_empty() { head_names.clone() } else { top.iter().map(|k| (0..k.len()).map(|d| label_of(k, d)).collect::<Vec<_>>().join(" · ")).collect() };
    let map = !rows.is_empty() && (7..=24).contains(&heads.len()) && categories.len() > 1;
    let series: Vec<BarSeries> = if rows.is_empty() {
        vec![BarSeries::new(&name(main), (0..head_names.len()).map(|h| shown(&[], Some(h), 0)).collect())]
    } else if heads.is_empty() || heads.len() > 12 {
        vec![BarSeries::new(&name(main), top.iter().map(|k| shown(k, None, 0)).collect())]
    } else {
        head_names.iter().enumerate().map(|(h, l)| BarSeries::new(l, top.iter().map(|k| shown(k, Some(h), 0)).collect())).collect()
    };
    if map {
        // Too many colours for bars; a map shows the whole table.
        let values: Vec<Vec<f64>> = top.iter().map(|k| (0..heads.len()).map(|h| shown(k, Some(h), 0)).collect()).collect();
        let (min, max) = values.iter().flatten().filter(|v| v.is_finite()).fold((f64::INFINITY, f64::NEG_INFINITY), |a, v| (a.0.min(*v), a.1.max(*v)));
        r.charts.push(Chart::new("pivot", name(main), ChartData::Heatmap { x: head_names, y: categories, values, min, max }).labels(&by(&p.columns), &by(&p.rows)));
    } else if categories.len() > 1 {
        let horizontal = categories.len() > 12 || categories.iter().any(|c| c.chars().count() > 18);
        let axis = if rows.is_empty() { by(&p.columns) } else { by(&p.rows) };
        let (x, y) = if horizontal { (name(main), String::new()) } else { (axis, name(main)) };
        r.charts.push(Chart::new("pivot", name(main), ChartData::Bar { categories, series, horizontal, stacked: false, markers: vec![], lines: vec![] }).labels(&x, &y));
    }
    r.tables.push(out);
    Ok(r)
}

/// What stands out: the largest and smallest group and the share of the first ones.
fn describe(p: &PivotParams, rows: &[Groups], keys: &[Vec<usize>], raw: &dyn Fn(&[usize], Option<usize>, usize) -> f64, r: &mut AnalysisResult) {
    if rows.is_empty() || keys.len() < 2 {
        return;
    }
    let v = &p.values[0];
    let mut list: Vec<(String, f64)> = keys.iter().map(|k| (k.iter().zip(rows).map(|(c, g)| g.labels[*c].as_str()).collect::<Vec<_>>().join(" · "), raw(k, None, 0))).filter(|x| x.1.is_finite()).collect();
    list.sort_by(|a, b| b.1.total_cmp(&a.1));
    let (Some(first), Some(last)) = (list.first(), list.last()) else { return };
    r.interpretation.push(tf!("{}: el mayor es «{}» ({}) y el menor «{}» ({}).", v.stat.of(&v.column), first.0, auto(first.1), last.0, auto(last.1)));
    let total: f64 = list.iter().map(|x| x.1).sum();
    if matches!(v.stat, Stat::Sum | Stat::Count) && last.1 >= 0.0 && total > 0.0 && list.len() > 4 {
        let mut acc = 0.0;
        let most = list.iter().take_while(|x| { let before = acc; acc += x.1; before < 0.8 * total }).count();
        r.interpretation.push(tf!("{} de los {} grupos reúnen el {} del total.", most, list.len(), pct(list[..most].iter().map(|x| x.1).sum::<f64>() / total, 1)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use stataxis_core::{table::epoch_ms, Column};

    fn table() -> Table {
        let d = |y, m, d| Some(epoch_ms(y, m, d));
        Table::new(vec![
            Column::text("zona", &[Some("N"), Some("N"), Some("S"), Some("S"), Some("S"), None]),
            Column::text("tipo", &[Some("a"), Some("b"), Some("a"), Some("a"), Some("b"), Some("a")]),
            Column::numeric("v", vec![10.0, 20.0, 1.0, 3.0, 5.0, f64::NAN]),
            Column { name: "f".into(), data: ColumnData::Datetime(vec![d(2024, 1, 5), d(2024, 5, 1), d(2025, 1, 6), d(2025, 1, 7), d(2025, 12, 31), None]) },
        ])
    }
    fn field(c: &str) -> Field {
        Field { column: c.into(), ..Field::default() }
    }
    fn params(rows: &[&str], columns: &[&str], stat: Stat, show: Show) -> PivotParams {
        PivotParams { rows: rows.iter().map(|c| field(c)).collect(), columns: columns.iter().map(|c| field(c)).collect(), values: vec![Value { column: "v".into(), stat, show }], filters: vec![], subtotals: true, totals: true, order: Order::Label }
    }
    fn run(p: &PivotParams) -> ResultTable {
        pivot(&table(), p, &RunContext::new(1)).unwrap().tables.remove(0)
    }
    fn numbers(t: &ResultTable) -> Vec<Vec<Option<f64>>> {
        t.rows.iter().map(|r| r.iter().skip_while(|c| !matches!(c, Cell::Num(_))).map(Cell::as_f64).collect()).collect()
    }

    #[test]
    fn totals_come_from_the_rows() {
        let t = run(&params(&["zona"], &["tipo"], Stat::Mean, Show::Value));
        assert_eq!(t.columns.iter().map(|c| c.label.as_str()).skip(1).take(2).collect::<Vec<_>>(), ["a", "b"]);
        // N, S, missing and grand total; the mean of all is not a mean of means.
        assert_eq!(numbers(&t)[0], [Some(10.0), Some(20.0), Some(15.0)]);
        assert_eq!(numbers(&t)[1], [Some(2.0), Some(5.0), Some(3.0)]);
        assert_eq!(numbers(&t)[3], [Some(14.0 / 3.0), Some(12.5), Some(7.8)]);
        assert_eq!(t.strong, [3]);
    }

    #[test]
    fn percentages_subtotals_and_order() {
        let t = run(&params(&["zona"], &["tipo"], Stat::Sum, Show::RowPercent));
        assert!((numbers(&t)[1][0].unwrap() - 4.0 / 9.0).abs() < 1e-12 && numbers(&t)[1][2] == Some(1.0));
        let mut p = params(&["zona", "tipo"], &[], Stat::Sum, Show::Value);
        p.order = Order::Ascending;
        let t = run(&p);
        // S goes before N because its total is smaller; what cannot be added goes last.
        let first: Vec<String> = t.rows.iter().map(|r| r[0].display(Nf::Auto)).collect();
        assert_eq!(first[0], "S");
        assert_eq!((numbers(&t)[2][0], numbers(&t)[5][0]), (Some(9.0), Some(30.0)));
        assert_eq!(t.strong, [2, 5, 7, 8]);
        assert!(pivot(&table(), &params(&["zona"], &[], Stat::Mean, Show::TotalPercent), &RunContext::new(1)).is_err());
    }

    #[test]
    fn counts_filters_and_periods() {
        let mut p = params(&["f"], &[], Stat::Count, Show::Value);
        p.rows[0].group = Grouping::Year;
        p.values.push(Value { column: "tipo".into(), stat: Stat::Unique, show: Show::Value });
        let t = run(&p);
        assert_eq!(numbers(&t), [vec![Some(2.0), Some(2.0)], vec![Some(3.0), Some(2.0)], vec![Some(0.0), Some(1.0)], vec![Some(5.0), Some(2.0)]]);
        p.filters = vec![Pick { column: "zona".into(), values: vec!["S".into()] }];
        assert_eq!(numbers(&run(&p))[0][0], Some(3.0));
        // 2025-01-06 was a Monday.
        let g = groups(&table(), &Field { column: "f".into(), group: Grouping::Weekday, width: None }).unwrap();
        assert_eq!(g.codes[2], 0);
        let g = groups(&table(), &Field { column: "v".into(), group: Grouping::Bins, width: Some(5.0) }).unwrap();
        assert_eq!(g.codes, [2, 3, 0, 0, 1, 4]);
        assert!(groups(&table(), &Field { column: "v".into(), group: Grouping::Year, width: None }).is_err());
    }
}
