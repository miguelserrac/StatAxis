//! Agreement between raters and reliability of a scale: kappa and alpha.

use crate::analysis::{p_metric, verdict};
use crate::assumptions::check;
use crate::correlation::pearson;
use crate::descriptive::{mean, std_dev, variance};
use crate::dist::{f_quantile, norm_quantile, norm_two_sided};
use crate::linalg::{eigen_symmetric, from_rows};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;
use stataxis_core::format::{num, pct};
use stataxis_core::{t, tf, AnalysisResult, BarSeries, Cell, Chart, ChartData, Marker, Metric, Module, NumberFormat as Nf, QuickAction, Result, ResultTable, Section, StatError, Status, Table};

fn confidence() -> f64 {
    0.95
}

fn check_confidence(c: f64) -> Result<()> {
    if c > 0.5 && c < 1.0 { Ok(()) } else { Err(StatError::invalid(t!("El nivel de confianza debe estar entre 50 % y 100 %."))) }
}

// -------------------------------------------------------------------- kappa

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum KappaMethod {
    /// Cohen con dos evaluadores y Fleiss con más.
    #[default]
    Auto,
    Cohen,
    Fleiss,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Weights {
    /// Todos los desacuerdos cuentan igual.
    #[default]
    None,
    /// Según la distancia entre categorías.
    Linear,
    /// Según el cuadrado de la distancia.
    Quadratic,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct KappaParams {
    /// Una columna por evaluador y una fila por caso.
    pub columns: Vec<String>,
    #[serde(default)]
    pub method: KappaMethod,
    /// Pesos de los desacuerdos, solo con Cohen y categorías ordenadas.
    #[serde(default)]
    pub weights: Weights,
    /// Categorías de menor a mayor, para los pesos. Las que falten van detrás, por orden alfabético.
    #[serde(default)]
    pub order: Vec<String>,
    #[serde(default = "confidence")]
    pub confidence: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Kappa {
    pub value: f64,
    pub observed: f64,
    pub expected: f64,
    /// Standard error, and the one that holds when agreement is by chance.
    pub se: f64,
    pub se_null: f64,
}

/// Cohen's kappa of a square table, with the errors of Fleiss, Cohen and Everitt.
pub fn cohen(counts: &[Vec<f64>], weights: Weights) -> Result<Kappa> {
    let k = counts.len();
    let n: f64 = counts.iter().flatten().sum();
    let w = |i: usize, j: usize| {
        let d = i.abs_diff(j) as f64 / (k.max(2) - 1) as f64;
        match weights {
            Weights::None => f64::from(i == j),
            Weights::Linear => 1.0 - d,
            Weights::Quadratic => 1.0 - d * d,
        }
    };
    let p = |i: usize, j: usize| counts[i][j] / n;
    let r: Vec<f64> = (0..k).map(|i| (0..k).map(|j| p(i, j)).sum()).collect();
    let c: Vec<f64> = (0..k).map(|j| (0..k).map(|i| p(i, j)).sum()).collect();
    let sum = |f: &dyn Fn(usize, usize) -> f64| (0..k).map(|i| (0..k).map(|j| f(i, j)).sum::<f64>()).sum::<f64>();
    let (observed, expected) = (sum(&|i, j| w(i, j) * p(i, j)), sum(&|i, j| w(i, j) * r[i] * c[j]));
    if 1.0 - expected < 1e-12 {
        return Err(StatError::invalid(t!("Todos los casos caen en la misma categoría: kappa no está definida.")));
    }
    let value = (observed - expected) / (1.0 - expected);
    // Mean weight of each row and column.
    let wr: Vec<f64> = (0..k).map(|i| (0..k).map(|j| w(i, j) * c[j]).sum()).collect();
    let wc: Vec<f64> = (0..k).map(|j| (0..k).map(|i| w(i, j) * r[i]).sum()).collect();
    let v = sum(&|i, j| p(i, j) * (w(i, j) - (wr[i] + wc[j]) * (1.0 - value)).powi(2)) - (value - expected * (1.0 - value)).powi(2);
    let v0 = sum(&|i, j| r[i] * c[j] * (w(i, j) - wr[i] - wc[j]).powi(2)) - expected * expected;
    Ok(Kappa { value, observed, expected, se: v.max(0.0).sqrt() / ((1.0 - expected) * n.sqrt()), se_null: v0.max(0.0).sqrt() / ((1.0 - expected) * n.sqrt()) })
}

/// Fleiss' kappa of the votes that each case gives to each category, and that
/// of each category with its error under chance. The error of the total
/// follows Gwet's linearisation over the cases.
pub fn fleiss(votes: &[Vec<f64>]) -> Result<(Kappa, Vec<f64>, f64)> {
    let (n, k) = (votes.len() as f64, votes.first().map_or(0, Vec::len));
    let m: f64 = votes.first().map_or(0.0, |v| v.iter().sum());
    if m < 2.0 || n < 2.0 {
        return Err(StatError::insufficient("Fleiss", 2, votes.len()));
    }
    let share: Vec<f64> = (0..k).map(|j| votes.iter().map(|v| v[j]).sum::<f64>() / (n * m)).collect();
    let expected: f64 = share.iter().map(|p| p * p).sum();
    if 1.0 - expected < 1e-12 {
        return Err(StatError::invalid(t!("Todos los casos caen en la misma categoría: kappa no está definida.")));
    }
    let agreement: Vec<f64> = votes.iter().map(|v| v.iter().map(|x| x * (x - 1.0)).sum::<f64>() / (m * (m - 1.0))).collect();
    let observed = agreement.iter().sum::<f64>() / n;
    let value = (observed - expected) / (1.0 - expected);
    let own = votes.iter().zip(&agreement).map(|(v, a)| {
        let chance: f64 = v.iter().zip(&share).map(|(x, p)| x / m * p).sum();
        (a - expected) / (1.0 - expected) - 2.0 * (1.0 - value) * (chance - expected) / (1.0 - expected)
    });
    let se = (own.map(|x| (x - value).powi(2)).sum::<f64>() / (n * (n - 1.0))).sqrt();
    let (pq, skew) = share.iter().fold((0.0, 0.0), |(a, b), p| (a + p * (1.0 - p), b + p * (1.0 - p) * (1.0 - 2.0 * p)));
    let se_null = (2.0 * (pq * pq - skew)).max(0.0).sqrt() / (pq * (n * m * (m - 1.0)).sqrt());
    let each = (0..k).map(|j| 1.0 - votes.iter().map(|v| v[j] * (m - v[j])).sum::<f64>() / (n * m * (m - 1.0) * share[j] * (1.0 - share[j]))).collect();
    Ok((Kappa { value, observed, expected, se, se_null }, each, (2.0 / (n * m * (m - 1.0))).sqrt()))
}

fn strength(k: f64) -> &'static str {
    // Landis and Koch's scale.
    match k {
        k if k < 0.0 => t!("peor que el azar"),
        k if k <= 0.2 => t!("muy débil"),
        k if k <= 0.4 => t!("débil"),
        k if k <= 0.6 => t!("moderado"),
        k if k <= 0.8 => t!("bueno"),
        _ => t!("muy bueno"),
    }
}

pub fn kappa(table: &Table, p: &KappaParams) -> Result<AnalysisResult> {
    check_confidence(p.confidence)?;
    let raters = &p.columns;
    if raters.len() < 2 {
        return Err(StatError::invalid(t!("Elige al menos dos columnas: una por evaluador.")));
    }
    let two = match p.method {
        KappaMethod::Auto => raters.len() == 2,
        KappaMethod::Cohen if raters.len() != 2 => return Err(StatError::invalid(tf!("La kappa de Cohen compara dos evaluadores y hay {}. Con más de dos, usa la de Fleiss.", raters.len()))),
        m => m == KappaMethod::Cohen,
    };
    let factors = raters.iter().map(|c| table.factor(c)).collect::<Result<Vec<_>>>()?;
    let rows: Vec<Vec<&str>> = (0..table.n_rows()).filter_map(|i| factors.iter().map(|f| f.codes[i].map(|c| f.levels[c].as_str())).collect()).collect();
    if rows.len() < 3 {
        return Err(StatError::insufficient(t!("Kappa"), 3, rows.len()));
    }
    let mut levels: Vec<&str> = rows.iter().flatten().copied().collect();
    let place = |l: &str| p.order.iter().position(|o| o == l).unwrap_or(usize::MAX);
    let value = |l: &str| l.parse::<f64>().ok();
    levels.sort_by(|a, b| place(a).cmp(&place(b)).then_with(|| match (value(a), value(b)) { (Some(x), Some(y)) => x.total_cmp(&y), _ => a.cmp(b) }));
    levels.dedup();
    if levels.len() < 2 {
        return Err(StatError::invalid(t!("Todos los casos caen en la misma categoría: kappa no está definida.")));
    }
    if levels.len() > 30 {
        return Err(StatError::invalid(tf!("Hay {} categorías distintas; el máximo es 30. Kappa compara clasificaciones, no medidas continuas.", levels.len())));
    }
    let at = |l: &str| levels.iter().position(|x| *x == l).unwrap_or(0);
    let codes: Vec<Vec<usize>> = rows.iter().map(|r| r.iter().map(|l| at(l)).collect()).collect();
    let (n, k, level) = (rows.len(), levels.len(), pct(p.confidence, 0));
    let z = norm_quantile(0.5 + p.confidence / 2.0);
    let mut out = AnalysisResult::new(Module::Stats, if two { t!("Kappa de Cohen") } else { t!("Kappa de Fleiss") });
    out.subtitle = raters.join(", ");
    let cross = |a: usize, b: usize| {
        let mut c = vec![vec![0.0; k]; k];
        codes.iter().for_each(|r| c[r[a]][r[b]] += 1.0);
        c
    };
    let limits = |x: &Kappa| (x.value - z * x.se, (x.value + z * x.se).min(1.0));
    let mut summary = ResultTable::new(
        "kappa",
        t!("Acuerdo corregido por el azar"),
        &[(t!("Medida"), Nf::Auto), ("κ", Nf::Auto), (t!("Error est."), Nf::Auto), (t!("IC inf."), Nf::Auto), (t!("IC sup."), Nf::Auto), (t!("Acuerdo observado"), Nf::Percent), (t!("Acuerdo por azar"), Nf::Percent), ("z", Nf::Auto), (t!("Valor p"), Nf::PValue)],
    );
    let mut line = |name: &str, x: &Kappa| {
        let (low, high) = limits(x);
        let z = x.value / x.se_null;
        summary.push(vec![name.into(), x.value.into(), x.se.into(), low.into(), high.into(), x.observed.into(), x.expected.into(), z.into(), norm_two_sided(z).into()]);
    };
    let main = if two {
        let c = cross(0, 1);
        let all = [(Weights::None, t!("Simple")), (Weights::Linear, t!("Ponderada (pesos lineales)")), (Weights::Quadratic, t!("Ponderada (pesos cuadráticos)"))];
        let main = cohen(&c, p.weights)?;
        // With two categories weighting changes nothing.
        for (w, name) in all.iter().filter(|(w, _)| k > 2 || *w == p.weights) {
            line(name, &cohen(&c, *w)?);
        }
        if k > 2 {
            summary.strong = vec![all.iter().position(|(w, _)| *w == p.weights).unwrap_or(0)];
        }
        out.tables.push(summary);
        let mut cols = vec![(raters[0].as_str(), Nf::Auto)];
        cols.extend(levels.iter().map(|l| (*l, Nf::Integer)));
        cols.push((t!("Total"), Nf::Integer));
        let mut t = ResultTable::new("cross", &tf!("{} (filas) frente a {} (columnas)", raters[0], raters[1]), &cols);
        for (l, r) in levels.iter().zip(&c) {
            let mut cells = vec![Cell::from(*l)];
            cells.extend(r.iter().map(|v| Cell::from(*v)));
            cells.push(r.iter().sum::<f64>().into());
            t.push(cells);
        }
        let mut last = vec![Cell::from(t!("Total"))];
        last.extend((0..k).map(|j| Cell::from(c.iter().map(|r| r[j]).sum::<f64>())));
        last.push(n.into());
        t.push(last);
        t.strong = vec![k];
        out.tables.push(t);
        out.charts.push(Chart::new("agreement", t!("Coincidencias entre evaluadores"), ChartData::Heatmap { x: levels.iter().map(|l| l.to_string()).collect(), y: levels.iter().map(|l| l.to_string()).collect(), max: c.iter().flatten().fold(1.0, |m, v| f64::max(m, *v)), values: c, min: 0.0 }).labels(&raters[1], &raters[0]));
        main
    } else {
        let votes: Vec<Vec<f64>> = codes.iter().map(|r| (0..k).map(|j| r.iter().filter(|c| **c == j).count() as f64).collect()).collect();
        let (main, each, se) = fleiss(&votes)?;
        line(t!("Todas las categorías"), &main);
        out.tables.push(summary);
        let mut t = ResultTable::new("categories", t!("Acuerdo en cada categoría"), &[(t!("Categoría"), Nf::Auto), (t!("Asignaciones"), Nf::Percent), ("κ", Nf::Auto), ("z", Nf::Auto), (t!("Valor p"), Nf::PValue)]);
        for (j, l) in levels.iter().enumerate() {
            let share = votes.iter().map(|v| v[j]).sum::<f64>() / (n * raters.len()) as f64;
            t.push(vec![(*l).into(), share.into(), each[j].into(), (each[j] / se).into(), norm_two_sided(each[j] / se).into()]);
        }
        out.tables.push(t);
        let mut pairs = ResultTable::new("pairs", t!("Kappa de Cohen de cada pareja de evaluadores"), &[(t!("Evaluador A"), Nf::Auto), (t!("Evaluador B"), Nf::Auto), ("κ", Nf::Auto), (t!("Acuerdo observado"), Nf::Percent)]).section(Section::Diagnostics);
        let mut grid = vec![vec![1.0; raters.len()]; raters.len()];
        for a in 0..raters.len() {
            for b in a + 1..raters.len() {
                // Two raters that never leave a category have no kappa.
                let x = cohen(&cross(a, b), Weights::None).ok();
                pairs.push(vec![raters[a].as_str().into(), raters[b].as_str().into(), x.map(|x| x.value).into(), x.map(|x| x.observed).into()]);
                grid[a][b] = x.map_or(f64::NAN, |x| x.value);
                grid[b][a] = grid[a][b];
            }
        }
        out.tables.push(pairs);
        out.charts.push(Chart::new("categories", t!("Kappa de cada categoría"), ChartData::Bar { categories: levels.iter().map(|l| l.to_string()).collect(), series: vec![BarSeries::new("κ", each)], horizontal: false, stacked: false, markers: vec![Marker::y(main.value, t!("total"))], lines: vec![] }).labels(t!("Categoría"), "κ"));
        out.charts.push(Chart::new("pairs", t!("Kappa entre evaluadores"), ChartData::Heatmap { x: raters.clone(), y: raters.clone(), values: grid, min: -1.0, max: 1.0 }));
        main
    };
    let mut shares = ResultTable::new("raters", t!("Uso de las categorías por evaluador"), &std::iter::once((t!("Evaluador"), Nf::Auto)).chain(levels.iter().map(|l| (*l, Nf::Percent))).collect::<Vec<_>>());
    for (r, name) in raters.iter().enumerate() {
        shares.push(std::iter::once(Cell::from(name.as_str())).chain((0..k).map(|j| Cell::from(codes.iter().filter(|c| c[r] == j).count() as f64 / n as f64))).collect());
    }
    out.tables.push(shares);
    out.charts.push(Chart::new("raters", t!("Uso de las categorías por evaluador"), ChartData::Bar { categories: raters.clone(), series: levels.iter().enumerate().map(|(j, l)| BarSeries::new(l, (0..raters.len()).map(|r| 100.0 * codes.iter().filter(|c| c[r] == j).count() as f64 / n as f64).collect())).collect(), horizontal: false, stacked: true, markers: vec![], lines: vec![] }).labels(t!("Evaluador"), "%"));
    let (low, high) = limits(&main);
    let test = norm_two_sided(main.value / main.se_null);
    let weighted = two && p.weights != Weights::None;
    out.metrics = vec![
        Metric::new("kappa", if weighted { t!("κ ponderada") } else { "κ" }, main.value),
        Metric::new("ci_low", &tf!("IC {} inf.", level), low),
        Metric::new("ci_high", &tf!("IC {} sup.", level), high),
        Metric::new("observed", t!("Acuerdo observado"), main.observed).format(Nf::Percent),
        Metric::new("expected", t!("Acuerdo por azar"), main.expected).format(Nf::Percent),
        p_metric(test, 1.0 - p.confidence),
        Metric::new("n", t!("Casos"), n).format(Nf::Integer),
    ];
    out.interpretation = vec![
        tf!("El acuerdo más allá del azar es {} (κ = {}; IC {}: {} a {}), según la escala de Landis y Koch.", strength(main.value), num(main.value, 3), level, num(low, 3), num(high, 3)),
        verdict(test, 1.0 - p.confidence, t!("El acuerdo es distinto del que daría el azar"), t!("El acuerdo no se distingue del que daría el azar")),
    ];
    if weighted {
        out.interpretation.push(tf!("Los desacuerdos cuentan según la distancia entre categorías, en este orden: {}.", levels.join(" < ")));
    }
    let lost = table.n_rows() - n;
    if lost > 0 {
        out.interpretation.push(tf!("Casos sin la valoración de algún evaluador, que no entran: {}.", lost));
    }
    // A category that takes nearly everything lowers kappa however good the agreement.
    let top = (0..k).map(|j| codes.iter().flatten().filter(|c| **c == j).count() as f64 / (n * raters.len()) as f64).fold(0.0, f64::max);
    out.assumptions.push(if top > 0.8 { check("prevalence", t!("Reparto de las categorías"), Status::Warn, tf!("Una categoría reúne el {} de las valoraciones. Kappa puede salir baja aunque el acuerdo sea alto; mira también el acuerdo observado.", pct(top, 0))) } else { check("prevalence", t!("Reparto de las categorías"), Status::Ok, t!("Ninguna categoría reúne casi todas las valoraciones.").into()) });
    out.assumptions.push(if n < 30 { check("sample_size", t!("Tamaño muestral"), Status::Warn, tf!("Con {} casos, el error estándar y el intervalo son aproximados; conviene tener al menos 30.", n)) } else { check("sample_size", t!("Tamaño muestral"), Status::Ok, tf!("{} casos: el error estándar asintótico es adecuado.", n)) });
    if weighted && levels.iter().any(|l| value(l).is_none()) && p.order.is_empty() {
        out.assumptions.push(check("order", t!("Orden de las categorías"), Status::Warn, tf!("Los pesos suponen este orden: {}. Si no es el correcto, indícalo en «Categorías de menor a mayor».", levels.join(" < "))));
    }
    out.assumptions.push(check("independent", t!("Valoraciones independientes"), Status::Ok, t!("Cada evaluador debe clasificar sin conocer la decisión de los demás, y los casos deben ser independientes. Los datos no permiten comprobarlo.").into()));
    Ok(out)
}

// -------------------------------------------------------------------- alpha

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct AlphaParams {
    /// Ítems de la escala, una columna por ítem y una fila por persona.
    pub columns: Vec<String>,
    /// Ítems redactados al revés, que se invierten antes de calcular.
    #[serde(default)]
    pub reversed: Vec<String>,
    #[serde(default = "confidence")]
    pub confidence: f64,
}

/// Cronbach's alpha of the items, one vector for each.
pub fn cronbach(items: &[Vec<f64>]) -> f64 {
    let k = items.len() as f64;
    let total: Vec<f64> = (0..items[0].len()).map(|i| items.iter().map(|v| v[i]).sum()).collect();
    k / (k - 1.0) * (1.0 - items.iter().map(|v| variance(v)).sum::<f64>() / variance(&total))
}

/// Feldt's limits.
pub fn alpha_limits(alpha: f64, n: usize, k: usize, confidence: f64) -> (f64, f64) {
    let (d1, d2) = (n as f64 - 1.0, (n as f64 - 1.0) * (k as f64 - 1.0));
    let q = (1.0 - confidence) / 2.0;
    (1.0 - (1.0 - alpha) * f_quantile(1.0 - q, d1, d2), 1.0 - (1.0 - alpha) * f_quantile(q, d1, d2))
}

/// Items without gaps, the reversed ones turned round, and their rows.
fn scale(table: &Table, p: &AlphaParams) -> Result<(Vec<usize>, Vec<Vec<f64>>)> {
    if p.columns.len() < 2 {
        return Err(StatError::invalid(t!("Elige al menos dos ítems.")));
    }
    let columns = p.columns.iter().map(|c| table.numeric(c)).collect::<Result<Vec<_>>>()?;
    let rows: Vec<usize> = (0..table.n_rows()).filter(|i| columns.iter().all(|c| c[*i].is_finite())).collect();
    if rows.len() < 3 {
        return Err(StatError::insufficient(t!("Alfa de Cronbach"), 3, rows.len()));
    }
    let mut items: Vec<Vec<f64>> = columns.iter().map(|c| rows.iter().map(|i| c[*i]).collect()).collect();
    for (name, v) in p.columns.iter().zip(&mut items) {
        let (low, high) = v.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), x| (a.min(*x), b.max(*x)));
        if low == high {
            return Err(StatError::invalid(tf!("Todas las personas tienen el mismo valor en «{}»: quítalo de la escala.", name)));
        }
        if p.reversed.contains(name) {
            v.iter_mut().for_each(|x| *x = low + high - *x);
        }
    }
    Ok((rows, items))
}

/// Mean score of each person in the scale, with the reversed items turned round.
pub fn scores(table: &Table, p: &AlphaParams) -> Result<(Vec<usize>, Vec<Vec<f64>>)> {
    let (rows, items) = scale(table, p)?;
    let score = (0..rows.len()).map(|i| items.iter().map(|v| v[i]).sum::<f64>() / items.len() as f64).collect();
    Ok((rows, vec![score]))
}

pub fn reliability(table: &Table, p: &AlphaParams) -> Result<AnalysisResult> {
    check_confidence(p.confidence)?;
    let (rows, items) = scale(table, p)?;
    let (n, k, level) = (rows.len(), items.len(), pct(p.confidence, 0));
    let total: Vec<f64> = (0..n).map(|i| items.iter().map(|v| v[i]).sum()).collect();
    if variance(&total) <= 1e-12 {
        return Err(StatError::invalid(t!("La suma de los ítems es igual en todas las personas: la fiabilidad no está definida.")));
    }
    let a = cronbach(&items);
    let (low, high) = alpha_limits(a, n, k, p.confidence);
    let corr: Vec<Vec<f64>> = (0..k).map(|i| (0..k).map(|j| if i == j { 1.0 } else { pearson(&items[i], &items[j]) }).collect()).collect();
    let average = (0..k).map(|i| (0..i).map(|j| corr[i][j]).sum::<f64>()).sum::<f64>() / (k * (k - 1) / 2) as f64;
    let standard = k as f64 * average / (1.0 + (k as f64 - 1.0) * average);
    let name = |i: usize| if p.reversed.contains(&p.columns[i]) { tf!("{} (invertido)", p.columns[i]) } else { p.columns[i].clone() };
    let names: Vec<String> = (0..k).map(name).collect();
    let mut out = AnalysisResult::new(Module::Stats, t!("Alfa de Cronbach"));
    out.subtitle = names.join(", ");
    out.metrics = vec![
        Metric::new("alpha", t!("Alfa de Cronbach"), a),
        Metric::new("ci_low", &tf!("IC {} inf.", level), low),
        Metric::new("ci_high", &tf!("IC {} sup.", level), high),
        Metric::new("standardized", t!("Alfa estandarizado"), standard),
        Metric::new("average_r", t!("Correlación media entre ítems"), average),
        Metric::new("items", t!("Ítems"), k).format(Nf::Integer),
        Metric::new("n", t!("Personas"), n).format(Nf::Integer),
    ];
    let mut table_items = ResultTable::new("items", t!("Ítems de la escala"), &[(t!("Ítem"), Nf::Auto), (t!("Media"), Nf::Auto), (t!("Desv. típica"), Nf::Auto), (t!("Correlación ítem-total"), Nf::Auto), (t!("Alfa sin el ítem"), Nf::Auto)]);
    let (mut own, mut without) = (vec![], vec![]);
    for (i, v) in items.iter().enumerate() {
        // Against the sum of the others, so that it does not correlate with itself.
        let rest: Vec<f64> = total.iter().zip(v).map(|(t, x)| t - x).collect();
        own.push(pearson(v, &rest));
        without.push(if k > 2 { let others: Vec<Vec<f64>> = items.iter().enumerate().filter(|(j, _)| *j != i).map(|(_, v)| v.clone()).collect(); cronbach(&others) } else { f64::NAN });
        table_items.push(vec![names[i].as_str().into(), mean(v).into(), std_dev(v).into(), own[i].into(), without[i].into()]);
    }
    out.tables.push(table_items);
    let quality = match a {
        a if a < 0.5 => t!("inaceptable"),
        a if a < 0.6 => t!("pobre"),
        a if a < 0.7 => t!("cuestionable"),
        a if a < 0.8 => t!("aceptable"),
        a if a < 0.9 => t!("buena"),
        _ => t!("excelente"),
    };
    out.interpretation = vec![tf!("La consistencia interna es {} (α = {}; IC {}: {} a {}).", quality, num(a, 3), level, num(low, 3), num(high, 3))];
    // Worth removing only when alpha rises clearly.
    let better: Vec<usize> = (0..k).filter(|i| without[*i] > a + 0.01).collect();
    if let Some(best) = better.iter().copied().max_by(|x, y| without[*x].total_cmp(&without[*y])) {
        out.interpretation.push(tf!("Sin «{}» el alfa subiría a {}. Antes de quitarlo, comprueba si mide lo mismo que los demás.", names[best], num(without[best], 3)));
    } else if k > 2 {
        out.interpretation.push(t!("Quitar un ítem no mejoraría el alfa de forma apreciable.").into());
    }
    if a > 0.95 {
        out.interpretation.push(t!("Un alfa tan alto suele indicar ítems redundantes, que preguntan casi lo mismo.").into());
    }
    let lost = table.n_rows() - n;
    if lost > 0 {
        out.interpretation.push(tf!("Personas con algún ítem en blanco, que no entran: {}.", lost));
    }
    let negative: Vec<usize> = (0..k).filter(|i| own[*i] < 0.0).collect();
    out.assumptions.push(if negative.is_empty() {
        check("direction", t!("Sentido de los ítems"), Status::Ok, t!("Todos los ítems se relacionan en el mismo sentido con los demás.").into())
    } else {
        let list = negative.iter().map(|i| names[*i].as_str()).collect::<Vec<_>>().join(", ");
        let mut c = check("direction", t!("Sentido de los ítems"), Status::Violated, tf!("Correlación negativa con el resto de la escala: {}. Puede estar redactado al revés; inviértelo solo si es así.", list));
        // Turning round an item already reversed puts it back.
        let reversed: Vec<&String> = p.columns.iter().enumerate().filter(|(i, c)| p.reversed.contains(c) != negative.contains(i)).map(|(_, c)| c).collect();
        c.action = Some(QuickAction { label: t!("Invertir y recalcular").into(), kind: "stats.reliability".into(), params: json!({ "reversed": reversed }), filter: None });
        c
    });
    if k > 2 {
        let (values, _) = eigen_symmetric(from_rows(&corr).as_ref())?;
        let mut values = values;
        values.sort_by(|a, b| b.total_cmp(a));
        let one = values[1] < 1.0 || values[0] / values[1] > 3.0;
        out.assumptions.push(check("dimension", t!("Una sola dimensión"), if one { Status::Ok } else { Status::Warn }, tf!("El primer componente reúne el {} de la varianza y el segundo el {}. {}", pct(values[0] / k as f64, 0), pct(values[1] / k as f64, 0), if one { t!("Es compatible con una escala que mide una sola cosa.") } else { t!("Puede haber más de una dimensión: el alfa supone una sola. Revísalo con un análisis factorial.") })));
        out.tables.push({
            let mut t = ResultTable::new("eigenvalues", t!("Componentes de la correlación entre ítems"), &[(t!("Componente"), Nf::Integer), (t!("Valor propio"), Nf::Auto), (t!("Varianza"), Nf::Percent)]).section(Section::Diagnostics);
            values.iter().enumerate().for_each(|(i, v)| t.push(vec![(i + 1).into(), (*v).into(), (v / k as f64).into()]));
            t
        });
    }
    out.assumptions.push(check("sample_size", t!("Tamaño muestral"), if n < 30 { Status::Warn } else { Status::Ok }, if n < 30 { tf!("{} personas son pocas para estimar la fiabilidad: mira la anchura del intervalo.", n) } else { tf!("{} personas en el análisis.", n) }));
    if k > 2 {
        out.charts.push(Chart::new("dropped", t!("Alfa al quitar cada ítem"), ChartData::Bar { categories: names.clone(), series: vec![BarSeries::new(t!("Alfa sin el ítem"), without)], horizontal: false, stacked: false, markers: vec![Marker::y(a, t!("con todos"))], lines: vec![] }).labels(t!("Ítem"), "α"));
    }
    out.charts.push(Chart::new("item_total", t!("Correlación de cada ítem con el resto"), ChartData::Bar { categories: names.clone(), series: vec![BarSeries::new(t!("Correlación ítem-total"), own)], horizontal: false, stacked: false, markers: vec![Marker::y(0.3, t!("mínimo habitual"))], lines: vec![] }).labels(t!("Ítem"), "r"));
    out.charts.push(Chart::new("correlations", t!("Correlación entre ítems"), ChartData::Heatmap { x: names.clone(), y: names, values: corr, min: -1.0, max: 1.0 }));
    Ok(out)
}
