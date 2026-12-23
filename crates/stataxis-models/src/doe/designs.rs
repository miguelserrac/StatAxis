//! Runs of the classical designs in coded units.

use stataxis_core::rng::{open_uniform, seeded_rng, StatRng};
use stataxis_core::{t, tf, Result, StatError};

/// Letters of the factors, without the I of the defining relation.
const LETTERS: [char; 23] = ['A', 'B', 'C', 'D', 'E', 'F', 'G', 'H', 'J', 'K', 'L', 'M', 'N', 'O', 'P', 'Q', 'R', 'S', 'T', 'U', 'V', 'W', 'X'];

pub fn letter(i: usize) -> String {
    LETTERS.get(i).map_or_else(|| format!("X{}", i + 1), char::to_string)
}

/// Name of an effect written as a set of factors.
pub fn word(mask: u32) -> String {
    (0..32).filter(|i| mask >> i & 1 == 1).map(letter).collect()
}

pub const ROMAN: [&str; 13] = ["", "I", "II", "III", "IV", "V", "VI", "VII", "VIII", "IX", "X", "XI", "XII"];

/// Generators of the usual fractions for `k` factors in `2^q` runs.
fn generators(k: usize, q: usize) -> Option<Vec<&'static str>> {
    let g: &str = match (k, q) {
        (3, 2) => "AB",
        (4, 3) => "ABC",
        (5, 3) => "AB AC",
        (6, 3) => "AB AC BC",
        (7, 3) => "AB AC BC ABC",
        (5, 4) => "ABCD",
        (6, 4) => "ABC BCD",
        (7, 4) => "ABC BCD ACD",
        (8, 4) => "BCD ACD ABC ABD",
        (9, 4) => "ABC BCD ACD ABD ABCD",
        (10, 4) => "ABC BCD ACD ABD ABCD AB",
        (11, 4) => "ABC BCD ACD ABD ABCD AB AC",
        (12, 4) => "ABC BCD ACD ABD ABCD AB AC AD",
        (13, 4) => "ABC BCD ACD ABD ABCD AB AC AD BC",
        (14, 4) => "ABC BCD ACD ABD ABCD AB AC AD BC BD",
        (15, 4) => "ABC BCD ACD ABD ABCD AB AC AD BC BD CD",
        (6, 5) => "ABCDE",
        (7, 5) => "ABCD ABDE",
        (8, 5) => "ABC ABD BCDE",
        (9, 5) => "BCDE ACDE ABDE ABCE",
        (10, 5) => "ABCD ABCE ABDE ACDE BCDE",
        (11, 5) => "ABC BCD CDE ACD ADE BDE",
        (7, 6) => "ABCDEF",
        (8, 6) => "ABCD ABEF",
        (9, 6) => "ABCD ACEF CDEF",
        (10, 6) => "BCDF ACDF ABDE ABCE",
        (11, 6) => "CDE ABCD ABF BDEF ADEF",
        (8, 7) => "ABCDEFG",
        (9, 7) => "ACDFG BCEFG",
        (10, 7) => "ABCG BCDE ACDF",
        (11, 7) => "ABCG BCDE ACDF ABCDEFG",
        _ => return None,
    };
    Some(g.split(' ').collect())
}

fn mask_of(word: &str) -> u32 {
    word.chars().map(|c| 1 << LETTERS.iter().position(|l| *l == c).unwrap_or(0)).sum()
}

/// Two-level fraction with everything needed to read it.
pub struct Fraction {
    pub runs: Vec<Vec<f64>>,
    /// Words of the defining relation.
    pub words: Vec<u32>,
    pub resolution: usize,
    pub generators: Vec<String>,
}

/// Every factor of a run in standard order: the first one changes fastest.
fn full(q: usize) -> Vec<Vec<f64>> {
    (0..1usize << q).map(|i| (0..q).map(|j| if i >> j & 1 == 1 { 1.0 } else { -1.0 }).collect()).collect()
}

pub fn fraction(k: usize, runs: usize) -> Result<Fraction> {
    let q = runs.trailing_zeros() as usize;
    if !runs.is_power_of_two() || q > k || k < 2 {
        return Err(StatError::invalid(tf!("Un diseño de dos niveles con {} factores no puede tener {} corridas: usa una potencia de 2 menor o igual que el factorial completo.", k, runs)));
    }
    let gens = if q == k { vec![] } else { generators(k, q).ok_or_else(|| StatError::invalid(tf!("No hay una fracción conocida de {} factores en {} corridas; prueba con otro número de corridas.", k, runs)))? };
    let masks: Vec<u32> = gens.iter().map(|g| mask_of(g)).collect();
    let mut table = full(q);
    for r in &mut table {
        for m in &masks {
            let v = (0..q).filter(|j| m >> j & 1 == 1).map(|j| r[j]).product();
            r.push(v);
        }
    }
    let own: Vec<u32> = masks.iter().enumerate().map(|(i, m)| m | 1 << (q + i)).collect();
    let mut words: Vec<u32> = (1..1usize << own.len()).map(|s| own.iter().enumerate().filter(|(i, _)| s >> i & 1 == 1).fold(0, |a, (_, w)| a ^ w)).collect();
    words.sort_by_key(|w| (w.count_ones(), *w));
    let resolution = words.first().map_or(0, |w| w.count_ones() as usize);
    let generators = gens.iter().enumerate().map(|(i, g)| format!("{} = {g}", letter(q + i))).collect();
    Ok(Fraction { runs: table, words, resolution, generators })
}

/// Numbers of runs available for `k` two-level factors, the full one included.
pub fn fractions(k: usize) -> Vec<usize> {
    (2..=k).filter(|q| *q == k || generators(k, *q).is_some()).map(|q| 1 << q).collect()
}

/// Main effects and double interactions that share an estimate.
pub fn aliases(k: usize, words: &[u32]) -> Vec<String> {
    let mut seen: Vec<u32> = vec![];
    let mut out = vec![];
    let ones = (0..k).map(|i| 1u32 << i);
    let twos = (0..k).flat_map(|i| (i + 1..k).map(move |j| 1u32 << i | 1 << j));
    for e in ones.chain(twos) {
        if seen.contains(&e) {
            continue;
        }
        let mut same: Vec<u32> = words.iter().map(|w| w ^ e).filter(|a| a.count_ones() <= 2 && *a != 0).collect();
        same.sort_by_key(|a| (a.count_ones(), *a));
        seen.push(e);
        seen.extend(&same);
        if !same.is_empty() {
            out.push(std::iter::once(e).chain(same).map(word).collect::<Vec<_>>().join(" = "));
        }
    }
    out
}

pub fn plackett_burman(k: usize, runs: Option<usize>) -> Result<Vec<Vec<f64>>> {
    const ROWS: [(usize, &str); 5] = [(8, "+++-+--"), (12, "++-+++---+-"), (16, "++++-+-++--+---"), (20, "++--++++-+-+----++-"), (24, "+++++-+-++--++--+-+----")];
    let (n, first) = ROWS.into_iter().find(|(n, _)| runs.map_or(*n > k && *n >= 12, |r| r == *n)).ok_or_else(|| StatError::invalid(t!("Los diseños de Plackett-Burman tienen 8, 12, 16, 20 o 24 corridas y admiten hasta 23 factores.")))?;
    if k >= n || k < 2 {
        return Err(StatError::invalid(tf!("Con {} corridas caben como mucho {} factores.", n, n - 1)));
    }
    let base: Vec<f64> = first.chars().map(|c| if c == '+' { 1.0 } else { -1.0 }).collect();
    let m = n - 1;
    let mut out: Vec<Vec<f64>> = (0..m).map(|i| (0..k).map(|j| base[(j + m - i) % m]).collect()).collect();
    out.push(vec![-1.0; k]);
    Ok(out)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Axial {
    /// La misma precisión a igual distancia del centro.
    #[default]
    Rotatable,
    /// Efectos cuadráticos independientes entre sí.
    Orthogonal,
    /// Puntos axiales en las caras: tres niveles por factor.
    Face,
    /// Girable, con los puntos axiales en los límites de cada factor.
    Inscribed,
}

/// Runs and distance of the axial points.
pub fn central_composite(k: usize, axial: Axial, centers: usize) -> Result<(Vec<Vec<f64>>, f64)> {
    if !(2..=8).contains(&k) {
        return Err(StatError::invalid(t!("El diseño central compuesto admite entre 2 y 8 factores.")));
    }
    // The smallest core that keeps double interactions clear of each other.
    let core = match k {
        2..=4 => 1 << k,
        5 => 16,
        6 => 32,
        _ => 64,
    };
    let mut out = fraction(k, core)?.runs;
    let nf = core as f64;
    let n = nf + (2 * k + centers) as f64;
    let a = match axial {
        Axial::Rotatable | Axial::Inscribed => nf.powf(0.25),
        Axial::Orthogonal => (((nf * n).sqrt() - nf) / 2.0).sqrt(),
        Axial::Face => 1.0,
    };
    for i in 0..k {
        for s in [-a, a] {
            out.push((0..k).map(|j| if i == j { s } else { 0.0 }).collect());
        }
    }
    out.extend(std::iter::repeat_n(vec![0.0; k], centers));
    if axial == Axial::Inscribed {
        out.iter_mut().flatten().for_each(|v| *v /= a);
    }
    Ok((out, a))
}

pub fn box_behnken(k: usize, centers: usize) -> Result<Vec<Vec<f64>>> {
    let pairs = |k: usize| (0..k).flat_map(|i| (i + 1..k).map(move |j| vec![i, j])).collect::<Vec<_>>();
    let blocks: Vec<Vec<usize>> = match k {
        3..=5 => pairs(k),
        6 => vec![vec![0, 1, 3], vec![1, 2, 4], vec![2, 3, 5], vec![0, 3, 4], vec![1, 4, 5], vec![0, 2, 5]],
        7 => vec![vec![3, 4, 5], vec![0, 5, 6], vec![1, 4, 6], vec![0, 1, 3], vec![2, 3, 6], vec![0, 2, 4], vec![1, 2, 5]],
        _ => return Err(StatError::invalid(t!("El diseño de Box-Behnken admite entre 3 y 7 factores."))),
    };
    let mut out = vec![];
    for b in blocks {
        for r in full(b.len()) {
            let mut row = vec![0.0; k];
            b.iter().zip(r).for_each(|(i, v)| row[*i] = v);
            out.push(row);
        }
    }
    out.extend(std::iter::repeat_n(vec![0.0; k], centers));
    Ok(out)
}

/// Proportions of a simplex lattice, or of a centroid design when `degree` is
/// missing; `inner` adds the centre and the points halfway to each vertex.
pub fn simplex(q: usize, degree: Option<usize>, inner: bool) -> Result<Vec<Vec<f64>>> {
    if !(2..=10).contains(&q) || degree.is_some_and(|m| !(1..=4).contains(&m)) {
        return Err(StatError::invalid(t!("Una mezcla admite entre 2 y 10 componentes y un retículo de grado 1 a 4.")));
    }
    let mut out: Vec<Vec<f64>> = vec![];
    if let Some(m) = degree {
        fn fill(left: usize, at: usize, row: &mut Vec<usize>, out: &mut Vec<Vec<usize>>) {
            if at + 1 == row.len() {
                row[at] = left;
                out.push(row.clone());
                return;
            }
            for v in (0..=left).rev() {
                row[at] = v;
                fill(left - v, at + 1, row, out);
            }
        }
        let mut whole = vec![];
        fill(m, 0, &mut vec![0; q], &mut whole);
        out.extend(whole.into_iter().map(|r| r.into_iter().map(|v| v as f64 / m as f64).collect()));
    } else {
        let mut sets: Vec<u32> = (1..1u32 << q).collect();
        sets.sort_by_key(|s| (s.count_ones(), *s));
        out.extend(sets.into_iter().map(|s| (0..q).map(|i| if s >> i & 1 == 1 { 1.0 / f64::from(s.count_ones()) } else { 0.0 }).collect()));
    }
    if inner {
        let c = 1.0 / q as f64;
        let mut extra = vec![vec![c; q]];
        extra.extend((0..q).map(|i| (0..q).map(|j| (c + if i == j { 1.0 } else { 0.0 }) / 2.0).collect()));
        for e in extra {
            if !out.iter().any(|r| r.iter().zip(&e).all(|(a, b)| (a - b).abs() < 1e-9)) {
                out.push(e);
            }
        }
    }
    Ok(out)
}

/// Orthogonal array with the position of the level of every factor, and its name.
pub fn taguchi(levels: &[usize], runs: Option<usize>) -> Result<(String, Vec<Vec<usize>>)> {
    let k = levels.len();
    let two = levels.iter().filter(|l| **l == 2).count();
    let three = levels.iter().filter(|l| **l == 3).count();
    let five = levels.iter().filter(|l| **l == 5).count();
    let none = || StatError::invalid(t!("No hay una matriz ortogonal para esa combinación de niveles. Usa todos los factores a 2, 3 o 5 niveles, o uno a 2 y hasta siete a 3."));
    let enough = |n: usize| runs.is_none_or(|r| r == n);
    if k < 2 {
        return Err(none());
    }
    if two == k {
        let (n, _) = [(4, 3), (8, 7), (12, 11), (16, 15), (32, 31)].into_iter().find(|(n, most)| k <= *most && enough(*n)).ok_or_else(none)?;
        let codes = |v: f64| usize::from(v > 0.0);
        if n == 12 {
            // First level everywhere in the first run, as it is usually printed.
            let mut a = plackett_burman(k, Some(12))?;
            a.rotate_right(1);
            return Ok(("L12".into(), a.into_iter().map(|r| r.into_iter().map(codes).collect()).collect()));
        }
        let q = usize::ilog2(n) as usize;
        // Columns in the order that keeps interactions away from the factors.
        let mut order: Vec<usize> = (0..q).map(|i| 1 << i).collect();
        if k == q + 1 {
            order.push(n - 1);
        }
        let mut rest: Vec<usize> = (1..n).filter(|m| !order.contains(m)).collect();
        rest.sort_by_key(|m| (m.count_ones() % 2 == 0, *m));
        order.extend(rest);
        return Ok((format!("L{n}"), (0..n).map(|r| (0..k).map(|c| (r & order[c]).count_ones() as usize % 2).collect()).collect()));
    }
    // Columns of a field of `b` elements: linear combinations of `q` digits.
    let field = |b: usize, q: usize| {
        let n = b.pow(q as u32);
        let digit = |v: usize, i: usize| v / b.pow(i as u32) % b;
        let mut columns: Vec<usize> = (0..q).map(|i| b.pow(i as u32)).collect();
        // One of every set of proportional combinations: its last digit is one.
        columns.extend((1..n).filter(|v| { let last = (0..q).rev().find(|i| digit(*v, *i) > 0).unwrap_or(0); digit(*v, last) == 1 && !v.is_power_of(b) }));
        (0..n).map(|r| (0..k).map(|c| (0..q).map(|i| digit(r, i) * digit(columns[c], i)).sum::<usize>() % b).collect()).collect::<Vec<Vec<usize>>>()
    };
    if three == k && k <= 4 && enough(9) {
        return Ok(("L9".into(), field(3, 2)));
    }
    if five == k && k <= 6 && enough(25) {
        return Ok(("L25".into(), field(5, 2)));
    }
    if two <= 1 && two + three == k && three <= 7 && enough(18) {
        const L18: [&str; 18] = ["11111111", "11222222", "11333333", "12112233", "12223311", "12331122", "13121323", "13232131", "13313212", "21133221", "21211332", "21322113", "22123132", "22231213", "22312321", "23132312", "23213123", "23321231"];
        let mut next = 1;
        let columns: Vec<usize> = levels.iter().map(|l| if *l == 2 { 0 } else { next += 1; next - 1 }).collect();
        return Ok(("L18".into(), L18.iter().map(|r| columns.iter().map(|c| usize::from(r.as_bytes()[*c] - b'1')).collect()).collect()));
    }
    if three == k && k <= 13 && enough(27) {
        return Ok(("L27".into(), field(3, 3)));
    }
    Err(none())
}

trait PowerOf {
    fn is_power_of(self, b: usize) -> bool;
}
impl PowerOf for usize {
    fn is_power_of(self, b: usize) -> bool {
        let mut v = self;
        while v > 1 && v % b == 0 {
            v /= b;
        }
        v == 1
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Order {
    Linear,
    /// Con interacciones dobles.
    Interactions,
    /// Con interacciones dobles y cuadrados.
    #[default]
    Quadratic,
}

/// Columns of a factor in the model of a D-optimal design: its coded value or
/// one contrast for every category but the first.
#[derive(Debug, Clone)]
pub enum Candidate {
    Number(Vec<f64>),
    Category(usize),
}

impl Candidate {
    fn len(&self) -> usize {
        match self {
            Self::Number(v) => v.len(),
            Self::Category(n) => *n,
        }
    }
}

fn expand(factors: &[Candidate], cell: &[usize], order: Order) -> Vec<f64> {
    let parts: Vec<Vec<f64>> = factors
        .iter()
        .zip(cell)
        .map(|(f, c)| match f {
            Candidate::Number(v) => vec![v[*c]],
            Candidate::Category(n) => (1..*n).map(|l| if *c == l { 1.0 } else if *c == 0 { -1.0 } else { 0.0 }).collect(),
        })
        .collect();
    let mut x = vec![1.0];
    parts.iter().for_each(|p| x.extend(p));
    if order != Order::Linear {
        for i in 0..parts.len() {
            for j in i + 1..parts.len() {
                x.extend(parts[i].iter().flat_map(|a| parts[j].iter().map(move |b| a * b)));
            }
        }
    }
    if order == Order::Quadratic {
        x.extend(factors.iter().zip(&parts).filter(|(f, _)| matches!(f, Candidate::Number(v) if v.len() > 2)).map(|(_, p)| p[0] * p[0]));
    }
    x
}

/// Number of coefficients of the model.
pub fn coefficients(factors: &[Candidate], order: Order) -> usize {
    expand(factors, &vec![0; factors.len()], order).len()
}

/// Runs chosen among all the combinations so that the coefficients of the
/// model are estimated with the least joint uncertainty. Returns the position
/// of every level and the efficiency.
pub fn d_optimal(factors: &[Candidate], order: Order, runs: usize, seed: u64) -> Result<(Vec<Vec<usize>>, f64)> {
    let cells = factors.iter().try_fold(1usize, |a, f| a.checked_mul(f.len())).filter(|c| *c <= 6_000).ok_or_else(|| StatError::invalid(t!("Hay más de 6000 combinaciones de niveles: reduce factores o niveles.")))?;
    let at = |mut i: usize| {
        let mut c = vec![0; factors.len()];
        for (k, f) in factors.iter().enumerate().rev() {
            c[k] = i % f.len();
            i /= f.len();
        }
        c
    };
    let rows: Vec<Vec<f64>> = (0..cells).map(|i| expand(factors, &at(i), order)).collect();
    let p = rows[0].len();
    if runs < p {
        return Err(StatError::invalid(tf!("El modelo tiene {} coeficientes: hacen falta al menos {} corridas.", p, p)));
    }
    if runs > 500 {
        return Err(StatError::invalid(t!("Un diseño D-óptimo admite hasta 500 corridas.")));
    }
    let mut rng = seeded_rng(seed, 3_000);
    let mut best: Option<(f64, Vec<usize>)> = None;
    let tries = (400_000_000 / (cells * runs * p * p)).clamp(2, 12);
    for _ in 0..tries {
        if let Some((d, chosen)) = exchange(&rows, runs, &mut rng) {
            if best.as_ref().is_none_or(|b| d > b.0 + 1e-9) {
                best = Some((d, chosen));
            }
        }
    }
    let (log, mut chosen) = best.ok_or_else(|| StatError::invalid(t!("Con esos niveles no se puede estimar el modelo: un término cuadrático necesita al menos tres niveles.")))?;
    chosen.sort_unstable();
    Ok((chosen.into_iter().map(at).collect(), (log / p as f64).exp() / runs as f64))
}

/// Inverse and logarithm of the determinant of the cross products.
fn information(rows: &[Vec<f64>], chosen: &[usize]) -> Option<(Vec<Vec<f64>>, f64)> {
    let p = rows[0].len();
    let mut a = vec![vec![0.0; 2 * p]; p];
    for i in chosen {
        for r in 0..p {
            for c in 0..p {
                a[r][c] += rows[*i][r] * rows[*i][c];
            }
        }
    }
    let scale = (0..p).map(|i| a[i][i]).fold(1e-300, f64::max);
    (0..p).for_each(|i| a[i][p + i] = 1.0);
    let mut log = 0.0;
    for k in 0..p {
        let pivot = (k..p).max_by(|x, y| a[*x][k].abs().total_cmp(&a[*y][k].abs()))?;
        if a[pivot][k].abs() < 1e-10 * scale {
            return None;
        }
        a.swap(k, pivot);
        log += a[k][k].abs().ln();
        let d = a[k][k];
        a[k].iter_mut().for_each(|v| *v /= d);
        for r in 0..p {
            if r != k && a[r][k] != 0.0 {
                let f = a[r][k];
                for c in 0..2 * p {
                    a[r][c] -= f * a[k][c];
                }
            }
        }
    }
    Some((a.into_iter().map(|r| r[p..].to_vec()).collect(), log))
}

/// Exchanges runs for candidates while the determinant grows.
fn exchange(rows: &[Vec<f64>], n: usize, rng: &mut StatRng) -> Option<(f64, Vec<usize>)> {
    let pick = |rng: &mut StatRng| ((open_uniform(rng) * rows.len() as f64) as usize).min(rows.len() - 1);
    let mut chosen: Vec<usize> = (0..n).map(|_| pick(rng)).collect();
    let mut state = None;
    for _ in 0..200 {
        state = information(rows, &chosen);
        if state.is_some() {
            break;
        }
        let k = ((open_uniform(rng) * n as f64) as usize).min(n - 1);
        chosen[k] = pick(rng);
    }
    let (mut inv, mut log) = state?;
    let form = |inv: &[Vec<f64>], a: &[f64]| inv.iter().map(|r| r.iter().zip(a).map(|(x, y)| x * y).sum::<f64>()).collect::<Vec<f64>>();
    let dot = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(x, y)| x * y).sum::<f64>();
    for _ in 0..60 {
        let mut moved = false;
        for slot in 0..n {
            let out = &rows[chosen[slot]];
            let vo = form(&inv, out);
            let doo = dot(&vo, out);
            let mut top = (1e-9, usize::MAX);
            for (c, r) in rows.iter().enumerate() {
                let dcc = dot(&form(&inv, r), r);
                let doc = dot(&vo, r);
                let gain = dcc - doo - (dcc * doo - doc * doc);
                if gain > top.0 {
                    top = (gain, c);
                }
            }
            if top.1 != usize::MAX {
                chosen[slot] = top.1;
                (inv, log) = information(rows, &chosen)?;
                moved = true;
            }
        }
        if !moved {
            break;
        }
    }
    Some((log, chosen))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn orthogonal(rows: &[Vec<f64>]) -> bool {
        let k = rows[0].len();
        (0..k).all(|i| rows.iter().map(|r| r[i]).sum::<f64>().abs() < 1e-9 && (i + 1..k).all(|j| rows.iter().map(|r| r[i] * r[j]).sum::<f64>().abs() < 1e-9))
    }

    #[test]
    fn fractions_have_their_published_resolution() {
        // Table of fractional factorials of the NIST handbook.
        for (k, runs, res) in [(3, 4, 3), (4, 8, 4), (5, 8, 3), (5, 16, 5), (6, 8, 3), (6, 16, 4), (6, 32, 6), (7, 8, 3), (7, 16, 4), (7, 32, 4), (7, 64, 7), (8, 16, 4), (8, 32, 4), (8, 64, 5), (9, 16, 3), (9, 32, 4), (9, 64, 4), (9, 128, 6), (10, 16, 3), (10, 32, 4), (10, 64, 4), (10, 128, 5), (11, 16, 3), (11, 32, 4), (11, 64, 4), (11, 128, 5), (15, 16, 3)] {
            let f = fraction(k, runs).unwrap();
            assert_eq!((f.runs.len(), f.resolution), (runs, res), "{k} in {runs}");
            assert!(orthogonal(&f.runs));
        }
        let f = fraction(4, 8).unwrap();
        assert_eq!(f.words.iter().map(|w| word(*w)).collect::<Vec<_>>(), ["ABCD"]);
        assert_eq!(aliases(4, &f.words), ["AB = CD", "AC = BD", "AD = BC"]);
        assert!(fraction(12, 32).is_err() && fraction(4, 6).is_err());
        assert_eq!(fractions(5), [8, 16, 32]);
    }

    #[test]
    fn screening_and_taguchi_arrays_are_orthogonal() {
        for n in [8, 12, 16, 20, 24] {
            assert!(orthogonal(&plackett_burman(n - 1, Some(n)).unwrap()), "{n}");
        }
        assert_eq!(plackett_burman(5, None).unwrap().len(), 12);
        for (levels, name) in [(vec![2; 3], "L4"), (vec![2; 7], "L8"), (vec![2; 11], "L12"), (vec![2; 15], "L16"), (vec![3; 4], "L9"), (vec![2, 3, 3, 3, 3, 3, 3, 3], "L18"), (vec![3; 13], "L27"), (vec![5; 6], "L25"), (vec![2; 20], "L32")] {
            let (found, rows) = taguchi(&levels, None).unwrap();
            assert_eq!(found, name);
            // Every pair of columns has all its combinations the same number of times.
            for i in 0..levels.len() {
                for j in i + 1..levels.len() {
                    let mut count = vec![0; levels[i] * levels[j]];
                    rows.iter().for_each(|r| count[r[i] * levels[j] + r[j]] += 1);
                    assert!(count.iter().all(|c| *c == rows.len() / count.len()), "{name} {i} {j}");
                }
            }
        }
        assert!(taguchi(&[2, 3, 4], None).is_err());
    }

    #[test]
    fn response_surface_designs() {
        let (r, a) = central_composite(3, Axial::Rotatable, 6).unwrap();
        assert_eq!(r.len(), 20);
        assert!((a - 1.681_792_830_5).abs() < 1e-9);
        assert_eq!(central_composite(5, Axial::Rotatable, 6).unwrap().1, 2.0);
        // Published distance for two factors and five centre points: 1.2671.
        let (r, a) = central_composite(2, Axial::Orthogonal, 5).unwrap();
        let n = r.len() as f64;
        let m: f64 = r.iter().map(|r| r[0] * r[0]).sum::<f64>() / n;
        assert!(r.iter().map(|r| (r[0] * r[0] - m) * (r[1] * r[1] - m)).sum::<f64>().abs() < 1e-9 && (a - 1.2671).abs() < 1e-4, "{a}");
        for (k, n) in [(3, 12), (4, 24), (5, 40), (6, 48), (7, 56)] {
            let r = box_behnken(k, 0).unwrap();
            assert_eq!(r.len(), n);
            assert!(orthogonal(&r));
            let used: Vec<usize> = (0..k).map(|j| r.iter().filter(|r| r[j] != 0.0).count()).collect();
            assert!(used.iter().all(|u| *u == used[0]));
        }
    }

    #[test]
    fn mixtures_add_to_one() {
        assert_eq!(simplex(3, Some(2), false).unwrap().len(), 6);
        assert_eq!(simplex(3, Some(3), false).unwrap().len(), 10);
        assert_eq!(simplex(4, None, false).unwrap().len(), 15);
        let r = simplex(3, Some(2), true).unwrap();
        assert_eq!(r.len(), 10);
        assert!(r.iter().all(|r| (r.iter().sum::<f64>() - 1.0).abs() < 1e-12));
    }

    #[test]
    fn best_runs_for_a_model() {
        // The factorial is optimal for a model with interactions: efficiency one.
        let two = || Candidate::Number(vec![-1.0, 1.0]);
        let (r, e) = d_optimal(&[two(), two(), two()], Order::Interactions, 8, 1).unwrap();
        assert_eq!(r.len(), 8);
        assert!((e - 1.0).abs() < 1e-9);
        // Quadratic model of two factors in nine runs: the 3^2 factorial, with
        // determinant 5184 of the cross products.
        let three = || Candidate::Number(vec![-1.0, 0.0, 1.0]);
        let (_, e) = d_optimal(&[three(), three()], Order::Quadratic, 9, 1).unwrap();
        assert!(e >= 5184f64.powf(1.0 / 6.0) / 9.0 - 1e-9, "{e}");
        assert!(d_optimal(&[three(), Candidate::Category(3)], Order::Quadratic, 6, 1).is_err());
        assert!(d_optimal(&[two(), Candidate::Category(3)], Order::Interactions, 9, 1).is_ok());
    }
}
