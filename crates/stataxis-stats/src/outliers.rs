//! Tests for outliers of a normal sample: Grubbs and the generalized ESD.

use crate::analysis::{check_alpha, default_alpha, p_metric, probability_paper};
use crate::assumptions::{check, normality};
use crate::descriptive::{box_group, iqr_outliers, mean, std_dev};
use crate::dist::{t_cdf, t_quantile};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;
use stataxis_core::format::{auto, num, p_value};
use stataxis_core::table::ColumnData;
use stataxis_core::{t, tf, AnalysisResult, Cell, Chart, ChartData, Marker, Metric, Module, NumberFormat as Nf, PointSet, QuickAction, Result, ResultTable, Section, StatError, Status, Table};

const KIND: &str = "stats.outliers";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OutlierMethod {
    /// Un solo valor anómalo.
    #[default]
    Grubbs,
    /// Hasta un número máximo de anómalos (ESD generalizado de Rosner).
    Esd,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    #[default]
    Both,
    High,
    Low,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct OutlierParams {
    pub column: String,
    /// Busca por separado en cada grupo.
    #[serde(default)]
    pub group: Option<String>,
    #[serde(default)]
    pub method: OutlierMethod,
    /// Con Grubbs, dónde se busca el anómalo.
    #[serde(default)]
    pub side: Side,
    /// Con ESD, máximo de anómalos de cada grupo. Sin indicar, el 10 % de los datos.
    #[serde(default)]
    pub max: Option<usize>,
    #[serde(default = "default_alpha")]
    pub alpha: f64,
    /// Columna que nombra las filas; por ejemplo, un código de muestra.
    #[serde(default)]
    pub id: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Extreme {
    /// Position in the sample.
    pub index: usize,
    pub statistic: f64,
    pub critical: f64,
}

/// The value furthest from the mean, in deviations.
fn furthest(v: &[(usize, f64)], side: Side) -> Option<(usize, f64)> {
    let x: Vec<f64> = v.iter().map(|v| v.1).collect();
    let (m, s) = (mean(&x), std_dev(&x));
    if s.is_nan() || s <= 1e-12 * m.abs().max(1e-300) {
        return None;
    }
    let score = |x: f64| match side {
        Side::Both => (x - m).abs() / s,
        Side::High => (x - m) / s,
        Side::Low => (m - x) / s,
    };
    (0..v.len()).map(|i| (i, score(v[i].1))).max_by(|a, b| a.1.total_cmp(&b.1).then(b.0.cmp(&a.0)))
}

/// Largest deviation that `n` normal values reach with probability `p` in one tail.
fn limit(n: f64, tail: f64) -> f64 {
    let t = t_quantile(1.0 - tail, n - 2.0);
    (n - 1.0) * t / ((n - 2.0 + t * t) * n).sqrt()
}

/// Grubbs' test with its p-value.
pub fn grubbs(v: &[f64], side: Side, alpha: f64) -> Option<(Extreme, f64)> {
    let all: Vec<(usize, f64)> = v.iter().copied().enumerate().collect();
    let n = v.len() as f64;
    if v.len() < 3 {
        return None;
    }
    let (index, g) = furthest(&all, side)?;
    let sides = if side == Side::Both { 2.0 } else { 1.0 };
    let below = (n - 1.0).powi(2) - n * g * g;
    let p = if below <= 0.0 { 0.0 } else { (sides * n * (1.0 - t_cdf(g * (n * (n - 2.0) / below).sqrt(), n - 2.0))).min(1.0) };
    Some((Extreme { index, statistic: g, critical: limit(n, alpha / (sides * n)) }, p))
}

/// Rosner's steps and how many of the values taken out are outliers.
pub fn esd(v: &[f64], max: usize, alpha: f64) -> (Vec<Extreme>, usize) {
    let mut left: Vec<(usize, f64)> = v.iter().copied().enumerate().collect();
    let mut steps = vec![];
    while steps.len() < max && left.len() > 2 {
        let Some((i, r)) = furthest(&left, Side::Both) else { break };
        let n = left.len() as f64;
        steps.push(Extreme { index: left[i].0, statistic: r, critical: limit(n, alpha / (2.0 * n)) });
        left.remove(i);
    }
    let found = steps.iter().rposition(|s| s.statistic > s.critical).map_or(0, |i| i + 1);
    (steps, found)
}

fn quoted(name: &str) -> String {
    let plain = name.chars().count() > 2 && name.chars().all(|c| c.is_alphanumeric() || c == '_') && !name.starts_with(|c: char| c.is_ascii_digit());
    if plain { name.into() } else { format!("`{name}`") }
}

/// Label of every row and the condition that leaves it out.
pub fn identify(table: &Table, id: Option<&String>, rows: &[usize]) -> Result<Vec<(String, String)>> {
    let by_row = |r: usize| (tf!("Fila {}", table.row_number(r)), format!("fila()<>{}", table.row_number(r)));
    let Some(name) = id.filter(|i| !i.is_empty()) else { return Ok(rows.iter().map(|r| by_row(*r)).collect()) };
    let f = table.factor(name)?;
    let mut uses = vec![0usize; f.levels.len()];
    f.codes.iter().flatten().for_each(|c| uses[*c] += 1);
    let text = matches!(table.column(name)?.data, ColumnData::Categorical { .. });
    Ok(rows
        .iter()
        .map(|r| match f.codes[*r] {
            Some(c) if uses[c] == 1 => {
                let v = &f.levels[c];
                (format!("{name} {v}"), if text { format!("{}<>\"{}\"", quoted(name), v.replace('"', "\"\"")) } else { format!("{}<>{v}", quoted(name)) })
            }
            _ => by_row(*r),
        })
        .collect())
}

/// Rows, values and name of each group.
fn samples(table: &Table, p: &OutlierParams) -> Result<Vec<(String, Vec<usize>, Vec<f64>)>> {
    let values = table.numeric(&p.column)?;
    let factor = p.group.as_ref().filter(|g| !g.is_empty()).map(|g| table.factor(g)).transpose()?;
    if let Some(f) = factor.as_ref().filter(|f| f.levels.len() > 50) {
        return Err(StatError::invalid(tf!("«{}» tiene {} grupos; el máximo es 50. Elige una variable categórica.", p.group.clone().unwrap_or_default(), f.levels.len())));
    }
    let mut out: Vec<(String, Vec<usize>, Vec<f64>)> = factor.as_ref().map_or(vec![(p.column.clone(), vec![], vec![])], |f| f.levels.iter().map(|l| (l.clone(), vec![], vec![])).collect());
    for (i, v) in values.iter().enumerate().filter(|v| v.1.is_finite()) {
        let k = match &factor {
            Some(f) => f.codes[i],
            None => Some(0),
        };
        if let Some(k) = k {
            out[k].1.push(i);
            out[k].2.push(*v);
        }
    }
    out.retain(|g| !g.1.is_empty());
    Ok(out)
}

pub fn outliers(table: &Table, p: &OutlierParams) -> Result<AnalysisResult> {
    check_alpha(p.alpha)?;
    let groups = samples(table, p)?;
    let split = p.group.as_ref().is_some_and(|g| !g.is_empty());
    if groups.iter().all(|g| g.2.len() < 3) {
        return Err(StatError::insufficient(t!("Valores anómalos"), 3, groups.iter().map(|g| g.2.len()).max().unwrap_or(0)));
    }
    let single = p.method == OutlierMethod::Grubbs;
    let mut out = AnalysisResult::new(Module::Stats, if single { t!("Contraste de Grubbs") } else { t!("ESD generalizado") });
    out.subtitle = if split { tf!("{} según {}", p.column, p.group.clone().unwrap_or_default()) } else { p.column.clone() };
    let all: Vec<usize> = groups.iter().flat_map(|g| g.1.iter().copied()).collect();
    let names = identify(table, p.id.as_ref(), &all)?;
    let name = |row: usize| all.iter().position(|r| *r == row).map(|i| &names[i]);
    let mut heads = vec![(t!("Grupo"), Nf::Auto), ("n", Nf::Integer), (t!("Paso"), Nf::Integer), (t!("Observación"), Nf::Auto), (p.column.as_str(), Nf::Auto), (if single { "G" } else { "R" }, Nf::Auto), (t!("Valor crítico"), Nf::Auto), (t!("Valor p"), Nf::PValue), (t!("Anómalo"), Nf::Auto)];
    // Only Grubbs has a p-value; the steps, only ESD; the group, only when there are some.
    let shown: Vec<usize> = (0..heads.len()).filter(|i| (*i != 0 || split) && (*i != 2 || !single) && (*i != 7 || single)).collect();
    heads = shown.iter().map(|i| heads[*i]).collect();
    let mut steps = ResultTable::new("steps", if single { t!("Valor más alejado") } else { t!("Valores extraídos, del más alejado al menos") }, &heads);
    let mut summary = ResultTable::new("summary", t!("Con y sin los anómalos"), &[(if split { t!("Grupo") } else { t!("Variable") }, Nf::Auto), (t!("Anómalos"), Nf::Integer), (t!("Media"), Nf::Auto), (t!("Media sin ellos"), Nf::Auto), (t!("Desv. típica"), Nf::Auto), (t!("Desv. sin ellos"), Nf::Auto)]);
    let mut flagged: Vec<(usize, f64, f64)> = vec![];
    let mut clean = vec![];
    let (mut first, mut skipped, mut near) = (None, vec![], 0);
    for (group, rows, v) in &groups {
        if v.len() < 3 {
            skipped.push(group.as_str());
            continue;
        }
        let (list, found, pv) = if single {
            match grubbs(v, p.side, p.alpha) {
                Some((e, pv)) => { let found = usize::from(pv < p.alpha); (vec![e], found, Some(pv)) }
                None => (vec![], 0, None),
            }
        } else {
            let max = p.max.unwrap_or_else(|| (v.len() / 10).max(1));
            if max == 0 || max * 2 > v.len() {
                return Err(StatError::invalid(tf!("El máximo de anómalos debe estar entre 1 y {}, la mitad de los datos de «{}».", v.len() / 2, group)));
            }
            let (list, found) = esd(v, max, p.alpha);
            (list, found, None)
        };
        if list.is_empty() {
            skipped.push(group.as_str());
            continue;
        }
        for (i, e) in list.iter().enumerate() {
            let row = rows[e.index];
            let cells: Vec<Cell> = vec![group.as_str().into(), v.len().into(), (i + 1).into(), name(row).map_or("", |n| n.0.as_str()).into(), v[e.index].into(), e.statistic.into(), e.critical.into(), pv.into(), Cell::Bool(i < found)];
            steps.push(shown.iter().map(|i| cells[*i].clone()).collect());
            if i < found {
                flagged.push((row, v[e.index], e.statistic));
            }
        }
        if first.as_ref().is_none_or(|(e, q, _): &(Extreme, Option<f64>, &str)| pv.zip(*q).map_or(list[0].statistic - list[0].critical > e.statistic - e.critical, |(a, b)| a < b)) {
            first = Some((list[0].clone(), pv, group.as_str()));
        }
        let rest: Vec<f64> = v.iter().enumerate().filter(|(i, _)| !list[..found].iter().any(|e| e.index == *i)).map(|(_, x)| *x).collect();
        near += iqr_outliers(&rest);
        summary.push(vec![group.as_str().into(), found.into(), mean(v).into(), mean(&rest).into(), std_dev(v).into(), std_dev(&rest).into()]);
        clean.push((group.clone(), rest));
    }
    let Some((e, pv, _)) = first else {
        return Err(StatError::invalid(t!("Todos los valores son iguales: no hay anómalos que buscar.")));
    };
    let n: usize = clean.iter().map(|g| g.1.len()).sum::<usize>() + flagged.len();
    out.metrics = vec![Metric::new("outliers", t!("Anómalos"), flagged.len()).format(Nf::Integer), Metric::new("statistic", if single { "G" } else { t!("R mayor") }, e.statistic), Metric::new("critical", t!("Valor crítico"), e.critical)];
    if let Some(v) = pv {
        out.metrics.push(p_metric(v, p.alpha));
    }
    out.metrics.push(Metric::new("n", "n", n).format(Nf::Integer));
    out.tables.extend([steps, summary]);

    let label = |row: usize| name(row).map_or_else(String::new, |n| n.0.clone());
    let filter = |row: usize| name(row).map_or_else(String::new, |n| n.1.clone());
    let who = flagged.iter().take(10).map(|(r, v, _)| format!("{} ({})", label(*r), auto(*v))).collect::<Vec<_>>().join("; ");
    out.interpretation = vec![if flagged.is_empty() {
        tf!("No se detectan valores anómalos en {} con α = {}.", p.column, num(p.alpha, 2))
    } else {
        tf!("Valores anómalos detectados con α = {}: {}{}.", num(p.alpha, 2), who, if flagged.len() > 10 { t!("; y otros") } else { "" })
    }];
    if let Some(v) = pv {
        out.interpretation.push(tf!("El valor más alejado está a {} desviaciones típicas de la media (valor crítico {}; {}).", num(e.statistic, 2), num(e.critical, 2), p_value(v)));
    }
    if !flagged.is_empty() {
        out.interpretation.push(t!("Que un valor sea anómalo no justifica por sí solo quitarlo: busca antes la causa, como un error de medida o de anotación. Al excluirlo se cambia el filtro y los datos quedan intactos.").into());
    }
    if split && single && clean.len() > 1 {
        out.interpretation.push(tf!("Se hace un contraste por grupo ({}): con tantos, alguno puede salir significativo por azar.", clean.len()));
    }
    if !skipped.is_empty() {
        out.interpretation.push(tf!("Grupos sin datos suficientes o con todos los valores iguales: {}.", skipped.join(", ")));
    }

    // Outliers themselves break normality, so it is checked without them.
    let mut normal = normality(&clean, p.alpha, None);
    normal.name = t!("Normalidad del resto de los datos").into();
    if normal.status == Status::Violated {
        normal.explanation = tf!("El resto de los datos no parece normal ({}). Estos contrastes suponen que lo es: con una distribución asimétrica o de colas largas señalan como anómalos valores legítimos. Prueba con una transformación o usa el diagrama de caja.", normal.p_value.map_or_else(String::new, p_value));
    }
    out.assumptions.push(normal);
    let least = clean.iter().map(|g| g.1.len()).min().unwrap_or(0) + if split { 0 } else { flagged.len() };
    out.assumptions.push(if single {
        let more = near > 0 || !flagged.is_empty();
        let mut c = check("masking", t!("Un solo anómalo"), if more { Status::Warn } else { Status::Ok }, if more { t!("Grubbs busca un único anómalo. Si hay varios, se tapan unos a otros: el ESD generalizado los busca a la vez.").to_string() } else { t!("No hay indicios de más anómalos que pudieran taparse entre sí.").to_string() });
        if more {
            c.action = Some(QuickAction { label: t!("Buscar varios con ESD").into(), kind: KIND.into(), params: json!({ "method": "esd" }), filter: None });
        }
        c
    } else if least < 15 {
        check("sample_size", t!("Tamaño muestral"), Status::Warn, tf!("La muestra más pequeña tiene {} datos. Los valores críticos del ESD son buenos a partir de 25 y aceptables desde 15.", least))
    } else {
        check("sample_size", t!("Tamaño muestral"), Status::Ok, t!("Hay datos suficientes para los valores críticos del ESD.").into())
    });
    if !flagged.is_empty() {
        let mut c = check("anomalies", t!("Observaciones anómalas"), Status::Warn, tf!("Detectadas: {}.", who));
        c.action = Some(QuickAction { label: if flagged.len() == 1 { t!("Excluirla y recalcular") } else { t!("Excluirlas y recalcular") }.into(), kind: KIND.into(), params: json!({}), filter: Some(flagged.iter().map(|f| filter(f.0)).collect::<Vec<_>>().join(" & ")) });
        out.assumptions.push(c);
    }

    let set = |title: &str, keep: &dyn Fn(usize) -> bool| {
        let picked: Vec<(usize, f64)> = groups.iter().flat_map(|g| g.1.iter().copied().zip(g.2.iter().copied())).filter(|x| keep(x.0)).collect();
        let x: Vec<f64> = picked.iter().map(|x| table.row_number(x.0) as f64).collect();
        let y: Vec<f64> = picked.iter().map(|x| x.1).collect();
        PointSet::new(title, &x, &y).labelled(picked.iter().map(|x| label(x.0)).collect())
    };
    let odd = |r: usize| flagged.iter().any(|f| f.0 == r);
    let mut points = vec![set(t!("Datos"), &|r| !odd(r))];
    if !flagged.is_empty() {
        points.push(set(t!("Anómalos"), &odd));
    }
    let mut markers = vec![];
    if let ([(_, _, v)], [(_, rest)]) = (&groups[..], &clean[..]) {
        // Where the first value taken out would have to be to be an outlier.
        let (m, s) = (mean(v), std_dev(v));
        let c = limit(v.len() as f64, p.alpha / (if single && p.side != Side::Both { 1.0 } else { 2.0 } * v.len() as f64));
        markers.push(Marker::y(m, t!("media")));
        if !single || p.side != Side::Low {
            markers.push(Marker::y(m + c * s, t!("límite")));
        }
        if !single || p.side != Side::High {
            markers.push(Marker::y(m - c * s, t!("límite")));
        }
        let labels: Vec<String> = groups[0].1.iter().filter(|r| !odd(**r)).map(|r| label(*r)).collect();
        let paper: Vec<(f64, String)> = rest.iter().copied().zip(labels).collect();
        let (chart, _) = probability_paper("probability", t!("Papel probabilístico sin los anómalos"), &p.column, &paper);
        out.charts.push(chart.section(Section::Diagnostics));
    }
    out.charts.insert(0, Chart::new("values", tf!("{} en el orden de la tabla", p.column), ChartData::Scatter { points, lines: vec![], bands: vec![], markers, vectors: vec![] }).labels(t!("Fila"), &p.column));
    out.charts.push(Chart::new("boxes", tf!("Diagrama de caja de {}", p.column), ChartData::Box { groups: groups.iter().map(|g| box_group(&g.0, &g.2)).collect() }).labels(p.group.as_deref().unwrap_or(""), &p.column));
    let list: Vec<_> = flagged.iter().map(|(r, v, s)| json!({ "label": label(*r), "filter": filter(*r), "severe": true, "studentized": s, "text": tf!("{} · a {} desviaciones", auto(*v), num(*s, 2)) })).collect();
    out.payload = json!({ "anomalies": list, "anomalies_title": t!("Valores anómalos") });
    Ok(out)
}
