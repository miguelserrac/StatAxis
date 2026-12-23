//! Frequency tables of one variable and cross tables of two.

use crate::analysis::contingency_visuals;
use crate::contingency::{chi_square, crosstab};
use crate::descriptive::histogram;
use crate::dist::chi2_sf;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use stataxis_core::format::{auto, num, p_value, pct};
use stataxis_core::{t, tf, AnalysisResult, AssumptionCheck, BarSeries, Cell, Chart, ChartData, ColumnData, Metric, Module, NumberFormat as Nf, Result, ResultTable, Section, StatError, Status, Table};

/// Different numbers above which a column is split into classes.
const DISTINCT: usize = 20;
const LEVELS: usize = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TabOrder {
    #[default]
    Label,
    /// Las más frecuentes primero.
    Frequency,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct TabulationParams {
    /// Columna que se tabula (las filas de la tabla cruzada).
    pub column: String,
    /// Segunda columna para una tabla cruzada.
    #[serde(default)]
    pub second: Option<String>,
    /// Número de clases de una columna numérica. Vacío: automático.
    #[serde(default)]
    pub classes: Option<usize>,
    #[serde(default)]
    pub order: TabOrder,
}

pub fn tabulation(table: &Table, p: &TabulationParams) -> Result<AnalysisResult> {
    if p.classes.is_some_and(|c| !(2..=200).contains(&c)) {
        return Err(StatError::invalid(t!("El número de clases debe estar entre 2 y 200.")));
    }
    match &p.second {
        Some(s) if *s == p.column => Err(StatError::invalid(t!("Elige dos columnas distintas."))),
        Some(s) => cross(table, &p.column, s),
        None => frequencies(table, p),
    }
}

fn frequencies(table: &Table, p: &TabulationParams) -> Result<AnalysisResult> {
    let c = &p.column;
    let mut out = AnalysisResult::new(Module::Stats, tf!("Tabla de frecuencias · {}", c));
    let classes = match &table.column(c)?.data {
        ColumnData::Numeric(v) => {
            let mut d: Vec<f64> = v.iter().copied().filter(|x| x.is_finite()).collect();
            d.sort_by(f64::total_cmp);
            d.dedup();
            p.classes.is_some() || d.len() > DISTINCT
        }
        _ => false,
    };
    let f = if classes { None } else { Some(table.factor(c)?) };
    let missing;
    // Name, optional limits and count of each row.
    let mut rows: Vec<(String, Option<(f64, f64)>, f64)>;
    if let Some(f) = &f {
        if f.levels.len() > LEVELS {
            return Err(StatError::invalid(tf!("«{}» tiene {} valores distintos; el máximo es {}.", c, f.levels.len(), LEVELS)));
        }
        let mut n = vec![0.0; f.levels.len()];
        f.codes.iter().flatten().for_each(|k| n[*k] += 1.0);
        missing = f.codes.iter().filter(|k| k.is_none()).count();
        rows = f.levels.iter().cloned().zip(n).map(|(l, n)| (l, None, n)).collect();
        if p.order == TabOrder::Frequency {
            rows.sort_by(|a, b| b.2.total_cmp(&a.2));
        }
    } else {
        let v = table.numeric_clean(c)?;
        missing = table.n_rows() - v.len();
        let (edges, n) = histogram(&v, p.classes);
        rows = edges.windows(2).zip(n).map(|(e, n)| (tf!("{} a {}", auto(e[0]), auto(e[1])), Some((e[0], e[1])), n)).collect();
    }
    let total: f64 = rows.iter().map(|r| r.2).sum();
    if total == 0.0 {
        return Err(StatError::insufficient(c, 1, 0));
    }
    let head: &[(&str, Nf)] = if classes {
        &[(t!("Clase"), Nf::Integer), (t!("Límite inferior"), Nf::Auto), (t!("Límite superior"), Nf::Auto), (t!("Punto medio"), Nf::Auto)]
    } else {
        &[(t!("Valor"), Nf::Auto)]
    };
    let rest = [(t!("Frecuencia"), Nf::Integer), (t!("Frecuencia relativa"), Nf::Percent), (t!("Frecuencia acumulada"), Nf::Integer), (t!("Relativa acumulada"), Nf::Percent)];
    let mut t = ResultTable::new("frequencies", t!("Tabla de frecuencias"), &[head, &rest].concat());
    let mut sum = 0.0;
    let mut cumulative = vec![];
    for (i, (name, limits, n)) in rows.iter().enumerate() {
        sum += n;
        cumulative.push(100.0 * sum / total);
        let mut line: Vec<Cell> = match limits {
            Some((a, b)) => vec![(i + 1).into(), (*a).into(), (*b).into(), ((a + b) / 2.0).into()],
            None => vec![name.as_str().into()],
        };
        line.extend([Cell::from(*n), (n / total).into(), sum.into(), (sum / total).into()]);
        t.push(line);
    }
    out.tables.push(t);
    out.metrics = vec![Metric::new("n", "n", total).format(Nf::Integer), Metric::new("levels", if classes { t!("Clases") } else { t!("Valores distintos") }, rows.len()).format(Nf::Integer), Metric::new("missing", t!("Celdas vacías"), missing).format(Nf::Integer)];
    let top = rows.iter().max_by(|a, b| a.2.total_cmp(&b.2).then(std::cmp::Ordering::Greater)).cloned().unwrap_or_default();
    out.interpretation.push(if classes { tf!("La clase más frecuente es la de {}, con {} casos ({}).", top.0, num(top.2, 0), pct(top.2 / total, 1)) } else { tf!("El valor más frecuente es «{}», con {} casos ({}).", top.0, num(top.2, 0), pct(top.2 / total, 1)) });
    if !classes && rows.len() > 1 {
        // Same expected count for every value.
        let e = total / rows.len() as f64;
        let x: f64 = rows.iter().map(|r| (r.2 - e).powi(2) / e).sum();
        let df = rows.len() as f64 - 1.0;
        let q = chi2_sf(x, df);
        out.metrics.extend([Metric::new("chi2", t!("χ² de igual frecuencia"), x), Metric::new("p_value", t!("Valor p"), q).format(Nf::PValue)]);
        out.interpretation.push(if q < 0.05 { tf!("Los valores no son igual de frecuentes ({}).", p_value(q)) } else { tf!("Las frecuencias son compatibles con que todos los valores sean igual de probables ({}).", p_value(q)) });
        out.assumptions.push(low_counts(e, if e < 5.0 { 1.0 } else { 0.0 }));
    }
    let shown = rows.len().min(60);
    out.charts.push(
        Chart {
            y2_label: t!("% acumulado").into(),
            ..Chart::new(
                "bars",
                tf!("Frecuencias de {}", c),
                ChartData::Bar {
                    categories: rows[..shown].iter().map(|r| r.0.clone()).collect(),
                    series: vec![BarSeries::new(t!("Frecuencia"), rows[..shown].iter().map(|r| r.2).collect())],
                    horizontal: false,
                    stacked: false,
                    markers: vec![],
                    lines: vec![BarSeries { secondary: true, ..BarSeries::new(t!("% acumulado"), cumulative[..shown].to_vec()) }],
                },
            )
        }
        .labels(c, t!("Frecuencia")),
    );
    if shown < rows.len() {
        out.interpretation.push(tf!("El gráfico muestra los {} primeros valores de {}.", shown, rows.len()));
    }
    if (2..=12).contains(&rows.len()) {
        out.charts.push(Chart::new("shares", t!("Reparto"), ChartData::Pie { categories: rows.iter().map(|r| r.0.clone()).collect(), values: rows.iter().map(|r| r.2).collect() }));
    }
    Ok(out)
}

fn low_counts(min: f64, share: f64) -> AssumptionCheck {
    let status = if min < 1.0 || share > 0.2 { Status::Violated } else if share > 0.0 { Status::Warn } else { Status::Ok };
    AssumptionCheck {
        key: "expected_counts".into(),
        name: t!("Frecuencias esperadas").into(),
        status,
        statistic: Some(min),
        p_value: None,
        explanation: tf!("Frecuencia esperada mínima {}; el {} de las celdas queda por debajo de 5.{}", num(min, 1), pct(share, 0), if status == Status::Violated { t!(" La aproximación χ² no es fiable: agrupa las categorías poco frecuentes.") } else { "" }),
        action: None,
    }
}

/// Goodman and Kruskal's lambda: how much the rows help to guess the column.
fn lambda(counts: &[Vec<f64>]) -> f64 {
    let max = |v: &[f64]| v.iter().copied().fold(0.0, f64::max);
    let columns: Vec<f64> = (0..counts[0].len()).map(|j| counts.iter().map(|r| r[j]).sum()).collect();
    let (n, best) = (columns.iter().sum::<f64>(), max(&columns));
    if n == best { 0.0 } else { (counts.iter().map(|r| max(r)).sum::<f64>() - best) / (n - best) }
}

fn cross(table: &Table, row: &str, col: &str) -> Result<AnalysisResult> {
    let tab = crosstab(&table.factor(row)?, &table.factor(col)?)?;
    let c = chi_square(&tab.counts)?;
    let flipped: Vec<Vec<f64>> = (0..tab.cols.len()).map(|j| tab.counts.iter().map(|r| r[j]).collect()).collect();
    let sums = |m: &[Vec<f64>]| m.iter().map(|r| r.iter().sum::<f64>()).collect::<Vec<_>>();
    let (by_row, by_col) = (sums(&tab.counts), sums(&flipped));
    let mut out = AnalysisResult::new(Module::Stats, tf!("Tabla cruzada · {} y {}", row, col));
    out.subtitle = tf!("{} casos", num(c.n, 0));
    let g: f64 = 2.0 * tab.counts.iter().flatten().zip(c.expected.iter().flatten()).filter(|(o, _)| **o > 0.0).map(|(o, e)| o * (o / e).ln()).sum::<f64>();
    let g_p = chi2_sf(g, c.df);
    out.metrics = vec![
        Metric::new("chi2", "χ²", c.statistic),
        Metric::new("df", t!("Grados de libertad"), c.df).format(Nf::Integer),
        Metric::new("p_value", t!("Valor p"), c.p_value).format(Nf::PValue).tone(if c.p_value < 0.05 { Status::Ok } else { Status::Warn }),
        Metric::new("cramers_v", t!("V de Cramér"), c.cramers_v),
        Metric::new("n", "n", c.n).format(Nf::Integer),
    ];
    // A table for each way of reading the same counts.
    let (n_rows, n_cols) = (tab.rows.len(), tab.cols.len());
    let grid = |id: &str, title: &str, f: Nf, value: &dyn Fn(usize, usize) -> f64, totals: (bool, bool), section: Section| {
        let mut head = vec![(row, Nf::Auto)];
        head.extend(tab.cols.iter().map(|c| (c.as_str(), f)));
        if totals.0 {
            head.push((t!("Total"), f));
        }
        let mut t = ResultTable::new(id, title, &head).section(section);
        for i in 0..n_rows + usize::from(totals.1) {
            let mut line = vec![Cell::from(if i < n_rows { tab.rows[i].as_str() } else { t!("Total") })];
            line.extend((0..n_cols + usize::from(totals.0)).map(|j| Cell::from(value(i, j))));
            t.push(line);
        }
        if totals.1 {
            t.strong.push(n_rows);
        }
        t
    };
    // The last row and column hold the totals.
    let count = |i: usize, j: usize| match (i < n_rows, j < n_cols) {
        (true, true) => tab.counts[i][j],
        (true, false) => by_row[i],
        (false, true) => by_col[j],
        _ => c.n,
    };
    out.tables = vec![
        grid("counts", t!("Recuentos"), Nf::Integer, &count, (true, true), Section::Summary),
        grid("row_share", t!("% de la fila"), Nf::Percent, &|i, j| count(i, j) / count(i, n_cols), (false, true), Section::Summary),
        grid("column_share", t!("% de la columna"), Nf::Percent, &|i, j| count(i, j) / count(n_rows, j), (true, false), Section::Summary),
        grid("share", t!("% del total"), Nf::Percent, &|i, j| count(i, j) / c.n, (true, true), Section::Summary),
    ];
    let mut m = ResultTable::new("association", t!("Medidas de asociación"), &[(t!("Medida"), Nf::Auto), (t!("Valor"), Nf::Auto), (t!("Valor p"), Nf::PValue)]);
    m.push(vec![t!("Chi-cuadrado de Pearson").into(), c.statistic.into(), c.p_value.into()]);
    m.push(vec![t!("Razón de verosimilitudes G").into(), g.into(), g_p.into()]);
    m.push(vec![t!("V de Cramér").into(), c.cramers_v.into(), Cell::Null]);
    m.push(vec![t!("Coeficiente de contingencia").into(), (c.statistic / (c.statistic + c.n)).sqrt().into(), Cell::Null]);
    m.push(vec![tf!("Lambda (predecir {})", col).as_str().into(), lambda(&tab.counts).into(), Cell::Null]);
    m.push(vec![tf!("Lambda (predecir {})", row).as_str().into(), lambda(&flipped).into(), Cell::Null]);
    out.tables.push(m);
    out.assumptions.push(low_counts(c.min_expected, c.low_expected_share));
    out.interpretation.push(if c.p_value < 0.05 { tf!("{} y {} están asociadas ({}); V de Cramér = {}.", row, col, p_value(c.p_value), num(c.cramers_v, 2)) } else { tf!("No hay evidencia de asociación entre {} y {} ({}).", row, col, p_value(c.p_value)) });
    let big = (0..n_rows).flat_map(|i| (0..n_cols).map(move |j| (i, j))).max_by(|a, b| tab.counts[a.0][a.1].total_cmp(&tab.counts[b.0][b.1]));
    if let Some((i, j)) = big {
        out.interpretation.push(tf!("La combinación más frecuente es «{}» con «{}»: {} casos, el {} del total.", tab.rows[i], tab.cols[j], num(tab.counts[i][j], 0), pct(tab.counts[i][j] / c.n, 1)));
    }
    let before = out.tables.len();
    contingency_visuals(&mut out, &tab, &c, row, col);
    // The counts with totals already say what the plain ones do.
    out.tables.remove(before);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use stataxis_core::Column;

    fn params(column: &str, second: Option<&str>, classes: Option<usize>) -> TabulationParams {
        TabulationParams { column: column.into(), second: second.map(Into::into), classes, order: TabOrder::Label }
    }
    fn close(a: f64, b: f64) {
        assert!((a - b).abs() <= 1e-9 * b.abs().max(1.0), "{a} != {b}");
    }

    /// Hair and eye colour of 40 people; constants from `scipy.stats.contingency`.
    #[test]
    fn cross_tables_have_totals_and_measures() {
        let cells = [("moreno", "azul", 4), ("moreno", "verde", 14), ("rubio", "azul", 12), ("rubio", "verde", 3), ("rojo", "azul", 2), ("rojo", "verde", 5)];
        let (mut a, mut b) = (vec![], vec![]);
        for (x, y, n) in cells {
            a.extend(vec![Some(x); n]);
            b.extend(vec![Some(y); n]);
        }
        let r = tabulation(&Table::new(vec![Column::text("pelo", &a), Column::text("ojos", &b)]), &params("pelo", Some("ojos"), None)).unwrap();
        let t = &r.tables[0];
        assert_eq!((t.rows[3][3].as_f64(), t.rows[0][3].as_f64(), t.strong.as_slice()), (Some(40.0), Some(18.0), [3].as_slice()));
        close(r.metric("chi2").unwrap(), 11.960878627545291);
        let g = r.tables.iter().find(|t| t.id == "association").unwrap();
        close(g.rows[1][1].as_f64().unwrap(), 12.593834984672274);
        // 40 people, 22 with green eyes: 14 + 12 + 5 right guesses knowing the hair.
        close(g.rows[4][1].as_f64().unwrap(), 9.0 / 18.0);
    }

    #[test]
    fn frequencies_accumulate() {
        let x: Vec<f64> = (0..100).map(f64::from).collect();
        let t = Table::new(vec![Column::numeric("x", x), Column::text("g", &(0..100).map(|i| (i > 9).then_some(if i % 4 == 0 { "a" } else { "b" })).collect::<Vec<_>>())]);
        let r = tabulation(&t, &params("x", None, Some(5))).unwrap();
        assert_eq!(r.tables[0].rows.len(), 5);
        assert_eq!(r.tables[0].rows[4][7].as_f64(), Some(1.0));
        let r = tabulation(&t, &params("g", None, None)).unwrap();
        assert_eq!((r.metric("missing"), r.metric("n")), (Some(10.0), Some(90.0)));
        // 22 and 68 against 45 and 45.
        close(r.metric("chi2").unwrap(), 2.0 * 23.0 * 23.0 / 45.0);
    }
}
