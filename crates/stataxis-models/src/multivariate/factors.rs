//! Exploratory factor analysis: common factors behind the correlations.

use super::{backward, complete, cross, eigen, forward, grid, log_det, root, sign, standardized};
use crate::analysis::{action, check};
use faer::Mat;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;
use stataxis_core::format::{num, p_value, pct};
use stataxis_core::{t, tf, AnalysisResult, BarSeries, Cell, Chart, ChartData, Marker, Metric, Module, NumberFormat as Nf, PointSet, Result, ResultTable, Section, StatError, Status, Table};
use stataxis_stats::dist::chi2_sf;
use stataxis_stats::linalg::inverse_spd;
use stataxis_stats::optimize::bfgs;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Extraction {
    /// Máxima verosimilitud.
    #[default]
    Ml,
    /// Mínimos residuos (ejes principales iterados).
    Minres,
    /// Componentes principales.
    Components,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Rotation {
    None,
    #[default]
    Varimax,
    Quartimax,
    /// Oblicua: los factores pueden correlacionarse.
    Promax,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct FactorParams {
    pub columns: Vec<String>,
    /// Número de factores; vacío, tantos como autovalores mayores que 1.
    #[serde(default)]
    pub factors: Option<usize>,
    #[serde(default)]
    pub extraction: Extraction,
    #[serde(default)]
    pub rotation: Rotation,
    /// Columna para colorear las puntuaciones.
    #[serde(default)]
    pub group: Option<String>,
}

/// Loadings by variable and factor, and what each variable keeps for itself.
#[derive(Debug, Clone)]
pub struct Factors {
    pub loadings: Vec<Vec<f64>>,
    pub uniqueness: Vec<f64>,
    /// Discrepancy between the correlations and the model.
    pub discrepancy: f64,
}

const FLOOR: f64 = 0.005;

/// Largest number of factors whose model has fewer parameters than data.
pub fn most_factors(p: usize) -> usize {
    (1..p).take_while(|k| (p - k) * (p - k) >= p + k).last().unwrap_or(1)
}

pub fn extract(r: &Mat<f64>, k: usize, how: Extraction) -> Result<Factors> {
    let p = r.nrows();
    if how == Extraction::Components {
        let (v, u) = eigen(r.as_ref())?;
        let loadings: Vec<Vec<f64>> = (0..p).map(|i| (0..k).map(|j| u[(i, j)] * v[j].max(0.0).sqrt()).collect()).collect();
        let uniqueness = loadings.iter().map(|l| 1.0 - l.iter().map(|v| v * v).sum::<f64>()).collect();
        return Ok(Factors { loadings, uniqueness, discrepancy: 0.0 });
    }
    // Uniqueness between a floor and one, without explicit bounds.
    let unique = |u: &[f64]| u.iter().map(|u| FLOOR + (1.0 - FLOOR) / (1.0 + (-u).exp())).collect::<Vec<f64>>();
    let solve = |psi: &[f64]| -> Option<(f64, Vec<Vec<f64>>)> {
        if how == Extraction::Ml {
            let s = Mat::from_fn(p, p, |i, j| r[(i, j)] / (psi[i] * psi[j]).sqrt());
            let (v, u) = eigen(s.as_ref()).ok()?;
            let f = v[k..].iter().map(|e| e - e.max(1e-300).ln() - 1.0).sum();
            Some((f, (0..p).map(|i| (0..k).map(|j| psi[i].sqrt() * u[(i, j)] * (v[j] - 1.0).max(0.0).sqrt()).collect()).collect()))
        } else {
            let s = Mat::from_fn(p, p, |i, j| r[(i, j)] - if i == j { psi[i] } else { 0.0 });
            let (v, u) = eigen(s.as_ref()).ok()?;
            let f = 0.5 * v.iter().enumerate().map(|(i, e)| if i < k { e.min(0.0).powi(2) } else { e * e }).sum::<f64>();
            Some((f, (0..p).map(|i| (0..k).map(|j| u[(i, j)] * v[j].max(0.0).sqrt()).collect()).collect()))
        }
    };
    let objective = |u: &[f64]| {
        let psi = unique(u);
        let Some((f, l)) = solve(&psi) else { return (f64::INFINITY, vec![0.0; p]) };
        let g = (0..p)
            .map(|i| {
                let gap = l[i].iter().map(|v| v * v).sum::<f64>() + psi[i] - r[(i, i)];
                let d = if how == Extraction::Ml { gap / (psi[i] * psi[i]) } else { gap };
                let s = (psi[i] - FLOOR) / (1.0 - FLOOR);
                d * (1.0 - FLOOR) * s * (1.0 - s)
            })
            .collect();
        (f, g)
    };
    // Start from the squared multiple correlations, as in the literature.
    let inv = inverse_spd(r.as_ref(), t!("la matriz de correlaciones"))?;
    let start: Vec<f64> = (0..p)
        .map(|i| {
            let psi = ((1.0 - 0.5 * k as f64 / p as f64) / inv[(i, i)]).clamp(0.02, 0.98);
            let s = (psi - FLOOR) / (1.0 - FLOOR);
            (s / (1.0 - s)).ln()
        })
        .collect();
    let m = bfgs(objective, &start, 2_000, 1e-11);
    if !m.converged {
        return Err(StatError::NotConverged(t!("la extracción de factores").into()));
    }
    let uniqueness = unique(&m.x);
    let (discrepancy, loadings) = solve(&uniqueness).ok_or_else(|| StatError::NotConverged(t!("la extracción de factores").into()))?;
    Ok(Factors { loadings, uniqueness, discrepancy })
}

/// Orthogonal rotation of pairs of factors: `gamma` is 1 for varimax and 0
/// for quartimax. The rows are normalised by their communality.
pub fn rotate(l: &[Vec<f64>], gamma: f64) -> Vec<Vec<f64>> {
    let (p, k) = (l.len() as f64, l[0].len());
    let h: Vec<f64> = l.iter().map(|r| r.iter().map(|v| v * v).sum::<f64>().sqrt().max(1e-12)).collect();
    let mut a: Vec<Vec<f64>> = l.iter().zip(&h).map(|(r, h)| r.iter().map(|v| v / h).collect()).collect();
    for _ in 0..500 {
        let mut widest = 0.0f64;
        for i in 0..k {
            for j in i + 1..k {
                let (mut su, mut sv, mut c, mut d) = (0.0, 0.0, 0.0, 0.0);
                for r in &a {
                    let (u, v) = (r[i] * r[i] - r[j] * r[j], 2.0 * r[i] * r[j]);
                    su += u;
                    sv += v;
                    c += u * u - v * v;
                    d += 2.0 * u * v;
                }
                let angle = (d - 2.0 * gamma * su * sv / p).atan2(c - gamma * (su * su - sv * sv) / p) / 4.0;
                widest = widest.max(angle.abs());
                let (s, co) = angle.sin_cos();
                for r in &mut a {
                    let (x, y) = (r[i], r[j]);
                    r[i] = co * x + s * y;
                    r[j] = co * y - s * x;
                }
            }
        }
        if widest < 1e-12 {
            break;
        }
    }
    a.iter().zip(&h).map(|(r, h)| r.iter().map(|v| v * h).collect()).collect()
}

/// Oblique rotation towards the fourth power of the varimax loadings, and the
/// correlations between factors.
pub fn promax(l: &[Vec<f64>]) -> Result<(Vec<Vec<f64>>, Mat<f64>)> {
    let k = l[0].len();
    let v = rotate(l, 1.0);
    let h: Vec<f64> = l.iter().map(|r| r.iter().map(|v| v * v).sum::<f64>().sqrt().max(1e-12)).collect();
    let x = Mat::from_fn(l.len(), k, |i, j| v[i][j] / h[i]);
    let y = Mat::from_fn(l.len(), k, |i, j| x[(i, j)] * x[(i, j)].abs().powi(3));
    let context = t!("la rotación promax");
    let c = stataxis_stats::linalg::solve_spd((x.transpose() * &x).as_ref(), (x.transpose() * &y).as_ref(), context)?;
    let d = inverse_spd((c.transpose() * &c).as_ref(), context)?;
    let c = Mat::from_fn(k, k, |i, j| c[(i, j)] * d[(j, j)].sqrt());
    let z = &x * &c;
    let phi = inverse_spd((c.transpose() * &c).as_ref(), context)?;
    Ok(((0..l.len()).map(|i| (0..k).map(|j| z[(i, j)] * h[i]).collect()).collect(), phi))
}

/// Sampling adequacy of all the variables and of each one.
pub fn kmo(r: &Mat<f64>) -> Result<(f64, Vec<f64>)> {
    let p = r.nrows();
    let inv = inverse_spd(r.as_ref(), t!("la matriz de correlaciones"))?;
    let part = |i: usize| {
        (0..p).filter(|j| *j != i).fold((0.0, 0.0), |(a, b), j| (a + r[(i, j)].powi(2), b + inv[(i, j)].powi(2) / (inv[(i, i)] * inv[(j, j)])))
    };
    let each: Vec<(f64, f64)> = (0..p).map(part).collect();
    let (a, b) = each.iter().fold((0.0, 0.0), |s, e| (s.0 + e.0, s.1 + e.1));
    Ok((a / (a + b), each.iter().map(|e| e.0 / (e.0 + e.1)).collect()))
}

pub fn factor_analysis(table: &Table, p: &FactorParams) -> Result<AnalysisResult> {
    let (rows, x) = complete(table, &p.columns, 3)?;
    let (n, v) = (rows.len(), p.columns.len());
    let z = standardized(&x);
    let r = cross(&z, &z);
    let chol = root(r.as_ref())?;
    let (values, _) = eigen(r.as_ref())?;
    let most = if p.extraction == Extraction::Components { v } else { most_factors(v) };
    let k = match p.factors {
        Some(k) if k < 1 || k > most => return Err(StatError::invalid(tf!("Con {} variables se pueden extraer entre 1 y {} factores.", v, most))),
        Some(k) => k,
        None => values.iter().filter(|e| **e > 1.0).count().clamp(1, most),
    };
    let f = extract(&r, k, p.extraction)?;
    let (mut l, mut phi) = match p.rotation {
        _ if k == 1 => (f.loadings.clone(), None),
        Rotation::None => (f.loadings.clone(), None),
        Rotation::Varimax => (rotate(&f.loadings, 1.0), None),
        Rotation::Quartimax => (rotate(&f.loadings, 0.0), None),
        Rotation::Promax => promax(&f.loadings).map(|(l, c)| (l, Some(c)))?,
    };
    // Factors from the one that explains most, all pointing to their variables.
    let weight = |j: usize| l.iter().map(|r| r[j] * r[j]).sum::<f64>();
    let mut order: Vec<usize> = (0..k).collect();
    order.sort_by(|a, b| weight(*b).total_cmp(&weight(*a)));
    let signs: Vec<f64> = order.iter().map(|j| if l.iter().map(|r| r[*j]).sum::<f64>() < 0.0 { -1.0 } else { 1.0 }).collect();
    l = l.iter().map(|r| order.iter().zip(&signs).map(|(j, s)| r[*j] * s).collect()).collect();
    phi = phi.map(|c| Mat::from_fn(k, k, |i, j| c[(order[i], order[j])] * signs[i] * signs[j]));
    let share: Vec<f64> = (0..k).map(|j| l.iter().map(|r| r[j] * r[j]).sum::<f64>() / v as f64).collect();
    let common = f.uniqueness.iter().map(|u| 1.0 - u).sum::<f64>() / v as f64;
    let names: Vec<String> = (1..=k).map(|j| tf!("Factor {}", j)).collect();

    let mut out = AnalysisResult::new(Module::Models, t!("Análisis factorial"));
    out.subtitle = match p.extraction {
        Extraction::Ml => t!("Máxima verosimilitud"),
        Extraction::Minres => t!("Mínimos residuos"),
        Extraction::Components => t!("Componentes principales"),
    }
    .into();
    let (adequacy, each) = kmo(&r)?;
    out.metrics = vec![
        Metric::new("factors", t!("Factores"), k).format(Nf::Integer),
        Metric::new("explained", t!("Varianza explicada"), common).format(Nf::Percent),
        Metric::new("kmo", t!("Índice KMO"), adequacy),
        Metric::new("n", t!("Observaciones"), n).format(Nf::Integer),
    ];
    let mut heads = names.clone();
    heads.extend([t!("Comunalidad").to_string(), t!("Especificidad").to_string(), "KMO".to_string()]);
    out.tables.push(grid("loadings", if p.rotation == Rotation::None || k == 1 { t!("Cargas") } else { t!("Cargas rotadas") }, t!("Variable"), &p.columns, &heads, |i, j| {
        Cell::from(if j < k { l[i][j] } else { [1.0 - f.uniqueness[i], f.uniqueness[i], each[i]][j - k] })
    }));
    let mut var = ResultTable::new("variance", t!("Varianza explicada"), &[(t!("Factor"), Nf::Auto), (t!("Suma de cuadrados"), Nf::Auto), (t!("Proporción"), Nf::Percent), (t!("Acumulada"), Nf::Percent)]);
    let mut sum = 0.0;
    for j in 0..k {
        sum += share[j];
        var.push(vec![names[j].as_str().into(), (share[j] * v as f64).into(), share[j].into(), sum.into()]);
    }
    if phi.is_none() {
        out.tables.push(var);
    }
    if let Some(c) = &phi {
        out.tables.push(grid("phi", t!("Correlaciones entre los factores"), t!("Factor"), &names, &names, |i, j| c[(i, j)].into()));
    }
    // Scores by regression on the correlations of variables and factors.
    let structure = Mat::from_fn(v, k, |i, j| phi.as_ref().map_or(l[i][j], |c| (0..k).map(|m| l[i][m] * c[(m, j)]).sum()));
    let w = backward(chol.as_ref(), forward(chol.as_ref(), structure.as_ref()).as_ref());
    let scores: Vec<Vec<f64>> = (0..k).map(|j| (0..n).map(|i| (0..v).map(|m| z[m][i] * w[(m, j)]).sum()).collect()).collect();
    out.tables.push(grid("weights", t!("Coeficientes para calcular las puntuaciones (variables tipificadas)"), t!("Variable"), &p.columns, &names, |i, j| w[(i, j)].into()));

    let bartlett = -(n as f64 - 1.0 - (2.0 * v as f64 + 5.0) / 6.0) * log_det(chol.as_ref());
    let q = chi2_sf(bartlett, (v * (v - 1)) as f64 / 2.0);
    let mut c = check(
        "correlation",
        t!("Correlación entre variables"),
        if q >= 0.05 { Status::Violated } else if adequacy < 0.6 { Status::Warn } else { Status::Ok },
        tf!("Bartlett: {}; índice KMO = {}. {}", p_value(q), num(adequacy, 2), if q >= 0.05 { t!("Las variables apenas se correlacionan: no hay factores comunes que buscar.") } else if adequacy < 0.6 { t!("Las variables comparten poca información; quita las de KMO más bajo.") } else { t!("Hay factores comunes que buscar.") }),
    );
    (c.statistic, c.p_value) = (Some(bartlett), Some(q));
    out.assumptions.push(c);
    let ratio = n as f64 / v as f64;
    out.assumptions.push(check("sample_size", t!("Tamaño muestral"), if ratio >= 5.0 && n >= 50 { Status::Ok } else { Status::Warn }, tf!("{} observaciones por variable.", num(ratio, 1))));
    let df = (((v - k) * (v - k)) as f64 - (v + k) as f64) / 2.0;
    if p.extraction == Extraction::Ml && df > 0.0 {
        let stat = (n as f64 - 1.0 - (2.0 * v as f64 + 5.0) / 6.0 - 2.0 * k as f64 / 3.0) * f.discrepancy;
        let q = chi2_sf(stat, df);
        let mut c = check("enough", t!("Número de factores suficiente"), if q >= 0.05 { Status::Ok } else { Status::Warn }, if q >= 0.05 { tf!("Los factores reproducen las correlaciones ({}).", p_value(q)) } else { tf!("Quedan correlaciones sin explicar ({}); con muchas filas el contraste detecta diferencias pequeñas.", p_value(q)) });
        (c.statistic, c.p_value) = (Some(stat), Some(q));
        if q < 0.05 && k < most {
            c.action = action(t!("Añadir un factor"), "models.factors", json!({ "factors": k + 1 }));
        }
        out.assumptions.push(c);
    }
    if p.extraction != Extraction::Components {
        let limit: Vec<&str> = p.columns.iter().zip(&f.uniqueness).filter(|(_, u)| **u < FLOOR * 1.05).map(|(c, _)| c.as_str()).collect();
        if !limit.is_empty() {
            let mut c = check("heywood", t!("Solución admisible"), Status::Warn, tf!("Los factores explican casi toda la varianza de {}: suele indicar demasiados factores o pocas filas.", limit.join(", ")));
            if k > 1 {
                c.action = action(t!("Quitar un factor"), "models.factors", json!({ "factors": k - 1 }));
            }
            out.assumptions.push(c);
        }
    }

    out.interpretation.push(if k == 1 { tf!("Un factor explica el {} de la varianza de las variables.", pct(common, 1)) } else { tf!("{} factores explican el {} de la varianza de las variables.", k, pct(common, 1)) });
    for (j, name) in names.iter().enumerate() {
        let mut own: Vec<usize> = (0..v).filter(|i| l[*i][j].abs() >= 0.4).collect();
        own.sort_by(|a, b| l[*b][j].abs().total_cmp(&l[*a][j].abs()));
        let list = own.iter().take(6).map(|i| format!("{} ({})", p.columns[*i], num(l[*i][j], 2))).collect::<Vec<_>>().join(", ");
        out.interpretation.push(if own.is_empty() { tf!("{} no tiene ninguna carga alta: probablemente sobra.", name) } else { tf!("{} agrupa {}.", name, list) });
    }
    let poor: Vec<&str> = p.columns.iter().zip(&f.uniqueness).filter(|(_, u)| **u > 0.7).map(|(c, _)| c.as_str()).collect();
    if !poor.is_empty() {
        out.interpretation.push(tf!("Los factores apenas recogen {}.", poor.join(", ")));
    }

    let shown = v.min(20);
    out.charts.push(
        Chart::new("loadings", t!("Mapa de cargas"), ChartData::Heatmap { x: names.clone(), y: p.columns.clone(), values: l.clone(), min: -1.0, max: 1.0 }).labels("", ""),
    );
    out.charts.push(
        Chart::new(
            "scree",
            t!("Gráfico de sedimentación"),
            ChartData::Bar { categories: (1..=shown).map(|i| i.to_string()).collect(), series: vec![BarSeries { name: t!("Autovalor").into(), values: values[..shown].to_vec(), ..Default::default() }], horizontal: false, stacked: false, markers: vec![Marker::y(1.0, "1")], lines: vec![] },
        )
        .labels(t!("Factor"), t!("Autovalor")),
    );
    if k >= 2 {
        let vectors = p.columns.iter().enumerate().map(|(i, c)| PointSet::new(c, &[l[i][0]], &[l[i][1]])).collect();
        let points = groups(table, p.group.as_ref(), &rows, &scores[0], &scores[1])?;
        out.charts.push(Chart::new("scores", t!("Puntuaciones y cargas"), ChartData::Scatter { points, lines: vec![], bands: vec![], markers: vec![], vectors }).labels(&names[0], &names[1]));
    }
    // What the factors leave between each pair of variables.
    let fitted = |i: usize, j: usize| (0..k).map(|m| f.loadings[i][m] * f.loadings[j][m]).sum::<f64>();
    let rest: Vec<Vec<f64>> = (0..v).map(|i| (0..v).map(|j| if i == j { 0.0 } else { r[(i, j)] - fitted(i, j) }).collect()).collect();
    let reach = rest.iter().flatten().fold(0.05f64, |m, v| m.max(v.abs()));
    out.charts.push(Chart::new("residuals", t!("Correlaciones que quedan sin explicar"), ChartData::Heatmap { x: p.columns.clone(), y: p.columns.clone(), values: rest, min: -reach, max: reach }).section(Section::Diagnostics));
    Ok(out)
}

/// Points split by the levels of an optional column.
pub(super) fn groups(table: &Table, group: Option<&String>, rows: &[usize], x: &[f64], y: &[f64]) -> Result<Vec<PointSet>> {
    let name = |i: usize| tf!("Fila {}", rows[i] + 1);
    let Some(g) = group else {
        return Ok(vec![PointSet::new(t!("Observaciones"), x, y).labelled((0..x.len()).map(name).collect())]);
    };
    let f = table.factor(g)?;
    if f.levels.len() > 12 {
        return Err(StatError::invalid(tf!("«{}» tiene {} categorías; para colorear el máximo es 12.", g, f.levels.len())));
    }
    let mut out = vec![];
    for (k, name_of) in f.levels.iter().map(String::as_str).enumerate().map(|(k, l)| (Some(k), l)).chain([(None, t!("Sin dato"))]) {
        let i: Vec<usize> = (0..x.len()).filter(|i| f.codes[rows[*i]] == k).collect();
        if !i.is_empty() {
            let pick = |v: &[f64]| i.iter().map(|i| v[*i]).collect::<Vec<f64>>();
            out.push(PointSet::new(name_of, &pick(x), &pick(y)));
        }
    }
    Ok(out)
}

/// Loadings of a column with a fixed sign.
pub(super) fn oriented(u: &Mat<f64>, j: usize) -> Vec<f64> {
    let s = sign((0..u.nrows()).map(|i| u[(i, j)]));
    (0..u.nrows()).map(|i| u[(i, j)] * s).collect()
}
