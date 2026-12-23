//! R-style formulas: `y ~ x1 + x2 + x1:x2 + C(cat) + I(x^2)`.

use stataxis_core::{t, tf};
use faer::Mat;
use stataxis_core::expr::Expression;
use stataxis_core::table::ColumnData;
use stataxis_core::{Column, Result, StatError, Table};
use std::collections::BTreeSet;

#[derive(Debug, Clone, PartialEq)]
enum Factor {
    /// Plain variable: numeric, or categorical when the column holds text.
    Var(String),
    /// `C(name)`: always categorical.
    Category(String),
    /// `I(expr)` or a function call such as `log(x)`.
    Expr(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Formula {
    response: Factor,
    terms: Vec<Vec<Factor>>,
    pub intercept: bool,
}

/// Model matrix built from the complete rows of a table.
pub struct Design {
    pub names: Vec<String>,
    pub x: Mat<f64>,
    pub y: Vec<f64>,
    pub response: String,
    pub intercept: bool,
    /// Original row index of every observation used.
    pub rows: Vec<usize>,
    /// Term of the formula of every column; `None` for the intercept.
    pub owner: Vec<Option<usize>>,
}

/// Value given to a variable when the model is evaluated at a chosen point.
#[derive(Debug, Clone, PartialEq)]
pub enum At {
    Number(f64),
    Level(String),
}

impl Design {
    pub fn n(&self) -> usize {
        self.y.len()
    }

    pub fn p(&self) -> usize {
        self.names.len()
    }

    /// Same model with some of its observations.
    pub fn keep(self, rows: &[usize]) -> Self {
        Self { x: Mat::from_fn(rows.len(), self.p(), |i, j| self.x[(rows[i], j)]), y: rows.iter().map(|i| self.y[*i]).collect(), rows: rows.iter().map(|i| self.rows[*i]).collect(), ..self }
    }
}

/// Splits on separators found outside parentheses and backticks.
fn split_top(s: &str, separators: &[char]) -> Vec<(char, String)> {
    let mut out = vec![(' ', String::new())];
    let (mut depth, mut quoted) = (0i32, false);
    for c in s.chars() {
        match c {
            '`' => quoted = !quoted,
            '(' if !quoted => depth += 1,
            ')' if !quoted => depth -= 1,
            _ => {}
        }
        if depth == 0 && !quoted && separators.contains(&c) {
            out.push((c, String::new()));
        } else if let Some(last) = out.last_mut() {
            last.1.push(c);
        }
    }
    out
}

fn bad(message: impl std::fmt::Display) -> StatError {
    StatError::invalid(tf!("Fórmula no válida: {}", message))
}

fn parse_factor(s: &str) -> Result<Factor> {
    let s = s.trim();
    if s.is_empty() {
        return Err(bad(t!("hay un término vacío.")));
    }
    if let Some(name) = s.strip_prefix('`').and_then(|r| r.strip_suffix('`')) {
        return Ok(Factor::Var(name.into()));
    }
    if let Some(open) = s.find('(') {
        let inner = s
            .strip_suffix(')')
            .ok_or_else(|| bad(tf!("paréntesis sin cerrar en «{}».", s)))?[open + 1..]
            .trim()
            .to_string();
        return match &s[..open] {
            "C" => match parse_factor(&inner)? {
                Factor::Var(n) => Ok(Factor::Category(n)),
                _ => Err(bad(t!("C(…) admite solo el nombre de una columna."))),
            },
            "I" => {
                Expression::parse(&inner)?;
                Ok(Factor::Expr(inner))
            }
            _ => {
                Expression::parse(s)?;
                Ok(Factor::Expr(s.into()))
            }
        };
    }
    if s.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '.') && !s.starts_with(|c: char| c.is_ascii_digit()) {
        Ok(Factor::Var(s.into()))
    } else {
        Err(bad(tf!("no se entiende «{}». Usa I(…) para operaciones y comillas invertidas para nombres con espacios.", s)))
    }
}

/// Name of a column as it is written in a formula.
pub fn quote(name: &str) -> String {
    let plain = !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '.') && !name.starts_with(|c: char| c.is_ascii_digit());
    if plain { name.into() } else { format!("`{name}`") }
}

fn source(f: &Factor) -> String {
    match f {
        Factor::Var(n) => quote(n),
        Factor::Category(n) => format!("C({})", quote(n)),
        Factor::Expr(e) if parse_factor(e).is_ok_and(|p| p == *f) => e.clone(),
        Factor::Expr(e) => format!("I({e})"),
    }
}

fn is_square(expression: &str, name: &str) -> bool {
    let e: String = expression.chars().filter(|c| !c.is_whitespace() && !matches!(c, '`' | '[' | ']')).collect();
    let n: String = name.chars().filter(|c| !c.is_whitespace()).collect();
    [format!("{n}^2"), format!("{n}**2"), format!("{n}*{n}")].contains(&e)
}

impl Formula {
    pub fn parse(source: &str) -> Result<Self> {
        let sides = split_top(source, &['~']);
        let [(_, left), (_, right)] = &sides[..] else {
            return Err(bad(t!("debe tener la forma «respuesta ~ predictores».")));
        };
        let response = parse_factor(left)?;
        let mut intercept = true;
        let mut terms: Vec<Vec<Factor>> = Vec::new();
        for (i, (sign, term)) in split_top(right, &['+', '-']).into_iter().enumerate() {
            let term = term.trim();
            match (sign, term) {
                (_, "") if i == 0 => continue,
                ('-', "1") | (_, "0") => {
                    intercept = false;
                    continue;
                }
                (_, "1") => continue,
                ('-', t) => return Err(bad(tf!("no se puede restar «{}»; solo se admite «- 1».", t))),
                _ => {}
            }
            let crossed = split_top(term, &['*']);
            let parts: Vec<Vec<Factor>> = crossed
                .iter()
                .map(|(_, p)| split_top(p, &[':']).iter().map(|(_, f)| parse_factor(f)).collect())
                .collect::<Result<_>>()?;
            if parts.len() > 6 {
                return Err(bad(t!("demasiadas variables cruzadas con «*».")));
            }
            // `a*b` expands to `a + b + a:b`, lower orders first.
            let mut masks: Vec<u32> = (1..1u32 << parts.len()).collect();
            masks.sort_by_key(|m| (m.count_ones(), *m));
            for mask in masks {
                let t: Vec<Factor> = (0..parts.len())
                    .filter(|k| mask >> k & 1 == 1)
                    .flat_map(|k| parts[k].clone())
                    .collect();
                if !terms.contains(&t) {
                    terms.push(t);
                }
            }
        }
        if terms.is_empty() && !intercept {
            return Err(bad(t!("el modelo no tiene ningún término.")));
        }
        Ok(Self { response, terms, intercept })
    }

    /// Every column the formula refers to.
    pub fn variables(&self) -> Result<Vec<String>> {
        let mut out = BTreeSet::new();
        for f in self.terms.iter().flatten().chain([&self.response]) {
            match f {
                Factor::Var(n) | Factor::Category(n) => {
                    out.insert(n.clone());
                }
                Factor::Expr(e) => out.extend(Expression::parse(e)?.variables().iter().cloned()),
            }
        }
        Ok(out.into_iter().collect())
    }

    pub fn design(&self, table: &Table) -> Result<Design> {
        let n = table.n_rows();
        let (response, y) = match &self.response {
            Factor::Category(c) => return Err(StatError::NotNumeric(c.clone())),
            f => {
                let mut cols = columns(f, table, false)?;
                if cols.len() != 1 {
                    return Err(StatError::NotNumeric(self.response_name()));
                }
                cols.swap_remove(0)
            }
        };
        let (names, cols, owner) = self.matrix(table)?;
        let rows: Vec<usize> = (0..n).filter(|i| y[*i].is_finite() && cols.iter().all(|c| c[*i].is_finite())).collect();
        if rows.len() < names.len() + 1 {
            return Err(StatError::insufficient(t!("el modelo"), names.len() + 1, rows.len()));
        }
        Ok(Design {
            x: Mat::from_fn(rows.len(), cols.len(), |i, j| cols[j][rows[i]]),
            y: rows.iter().map(|i| y[*i]).collect(),
            names,
            response,
            intercept: self.intercept,
            rows,
            owner,
        })
    }

    /// Names, columns and owner term of the model matrix for every row.
    #[allow(clippy::type_complexity)]
    fn matrix(&self, table: &Table) -> Result<(Vec<String>, Vec<Vec<f64>>, Vec<Option<usize>>)> {
        let n = table.n_rows();
        let mut names = Vec::new();
        let mut cols: Vec<Vec<f64>> = Vec::new();
        let mut owner = Vec::new();
        if self.intercept {
            names.push(t!("(Intercepto)").to_string());
            cols.push(vec![1.0; n]);
            owner.push(None);
        }
        let mut full_dummy = !self.intercept;
        for (index, term) in self.terms.iter().enumerate() {
            let mut acc: Vec<(String, Vec<f64>)> = Vec::new();
            for (k, f) in term.iter().enumerate() {
                // Without intercept the first factor keeps all its levels.
                let is_cat = is_categorical(f, table)?;
                let keep_all = is_cat && full_dummy && term.len() == 1;
                full_dummy &= !keep_all;
                let fc = columns(f, table, keep_all)?;
                acc = if k == 0 {
                    fc
                } else {
                    acc.iter()
                        .flat_map(|(an, av)| {
                            fc.iter().map(move |(bn, bv)| {
                                (format!("{an}:{bn}"), av.iter().zip(bv).map(|(a, b)| a * b).collect())
                            })
                        })
                        .collect()
                };
            }
            for (name, v) in acc {
                names.push(name);
                cols.push(v);
                owner.push(Some(index));
            }
            if cols.len() > 500 {
                return Err(StatError::invalid(t!("El modelo tendría más de 500 coeficientes; reduce las categorías.")));
            }
        }
        Ok((names, cols, owner))
    }

    /// Rows of the model matrix at chosen points, with the levels of the data.
    pub fn at(&self, table: &Table, points: &[Vec<(String, At)>]) -> Result<Vec<Vec<f64>>> {
        let used: Vec<String> = self.predictors()?;
        let columns = used
            .iter()
            .map(|name| {
                let value = |p: &Vec<(String, At)>| p.iter().find(|x| x.0 == *name).map(|x| x.1.clone());
                let data = match &table.column(name)?.data {
                    ColumnData::Numeric(v) => ColumnData::Numeric(v.iter().copied().chain(points.iter().map(|p| if let Some(At::Number(x)) = value(p) { x } else { f64::NAN })).collect()),
                    ColumnData::Categorical { codes, levels } => {
                        let code = |l: &str| levels.iter().position(|x| x == l).map_or(stataxis_core::table::NULL_CODE, |c| c as u32);
                        let added = points.iter().map(|p| if let Some(At::Level(l)) = value(p) { code(&l) } else { stataxis_core::table::NULL_CODE });
                        ColumnData::Categorical { codes: codes.iter().copied().chain(added).collect(), levels: levels.clone() }
                    }
                    ColumnData::Datetime(_) => return Err(StatError::NotNumeric(name.clone())),
                };
                Ok(Column { name: name.clone(), data })
            })
            .collect::<Result<Vec<_>>>()?;
        let n = table.n_rows();
        let (_, cols, _) = self.matrix(&Table::new(columns))?;
        Ok((n..n + points.len()).map(|i| cols.iter().map(|c| c.get(i).copied().unwrap_or(1.0)).collect()).collect())
    }

    /// Columns used by the terms, in order of appearance.
    pub fn predictors(&self) -> Result<Vec<String>> {
        let mut out: Vec<String> = Vec::new();
        for f in self.terms.iter().flatten() {
            let names = match f {
                Factor::Var(n) | Factor::Category(n) => vec![n.clone()],
                Factor::Expr(e) => Expression::parse(e)?.variables().to_vec(),
            };
            for n in names {
                if !out.contains(&n) {
                    out.push(n);
                }
            }
        }
        Ok(out)
    }

    /// Whether the model treats a column as a set of categories.
    pub fn is_categorical(&self, name: &str, table: &Table) -> Result<bool> {
        Ok(matches!(table.column(name)?.data, ColumnData::Categorical { .. }) || self.terms.iter().flatten().any(|f| *f == Factor::Category(name.into())))
    }

    pub fn len(&self) -> usize {
        self.terms.len()
    }

    pub fn is_empty(&self) -> bool {
        self.terms.is_empty()
    }

    /// Term written as in a formula.
    pub fn term(&self, index: usize) -> String {
        self.terms[index].iter().map(source).collect::<Vec<_>>().join(":")
    }

    /// Formula with only some of the terms.
    pub fn with_terms(&self, keep: &[usize]) -> String {
        let mut parts: Vec<String> = keep.iter().map(|k| self.term(*k)).collect();
        if parts.is_empty() {
            parts.push("1".into());
        }
        if !self.intercept {
            parts.push("0".into());
        }
        format!("{} ~ {}", source(&self.response), parts.join(" + "))
    }

    /// Whether `outer` only makes sense with `inner` in the model: the parts of
    /// an interaction and the linear term of a quadratic one.
    pub fn requires(&self, outer: usize, inner: usize) -> bool {
        let (o, i) = (&self.terms[outer], &self.terms[inner]);
        if o.len() > i.len() {
            return i.iter().all(|f| o.contains(f));
        }
        matches!((&o[..], &i[..]), ([Factor::Expr(e)], [Factor::Var(x)]) if is_square(e, x))
    }

    /// Variables with a linear and a quadratic term, and no other one, with the
    /// position of both terms.
    pub fn quadratics(&self) -> Vec<(String, usize, usize)> {
        let uses = |f: &Factor, name: &str| match f {
            Factor::Var(n) | Factor::Category(n) => n == name,
            Factor::Expr(e) => Expression::parse(e).is_ok_and(|e| e.variables().iter().any(|v| v == name)),
        };
        let mut out = Vec::new();
        for (i, t) in self.terms.iter().enumerate() {
            let [Factor::Var(x)] = &t[..] else { continue };
            let square = self.terms.iter().position(|t| matches!(&t[..], [Factor::Expr(e)] if is_square(e, x)));
            if let Some(j) = square {
                if self.terms.iter().filter(|t| t.iter().any(|f| uses(f, x))).count() == 2 {
                    out.push((x.clone(), i, j));
                }
            }
        }
        out
    }

    pub fn response_name(&self) -> String {
        match &self.response {
            Factor::Var(s) | Factor::Category(s) | Factor::Expr(s) => s.clone(),
        }
    }
}

fn is_categorical(f: &Factor, t: &Table) -> Result<bool> {
    Ok(match f {
        Factor::Category(_) => true,
        Factor::Var(n) => matches!(t.column(n)?.data, ColumnData::Categorical { .. }),
        Factor::Expr(_) => false,
    })
}

fn columns(f: &Factor, t: &Table, keep_all: bool) -> Result<Vec<(String, Vec<f64>)>> {
    match f {
        Factor::Expr(src) => {
            let e = Expression::parse(src)?;
            let vars: Vec<&[f64]> = e.variables().iter().map(|v| t.numeric(v)).collect::<Result<_>>()?;
            let mut row = vec![0.0; vars.len()];
            let v = (0..t.n_rows())
                .map(|i| {
                    for (r, c) in row.iter_mut().zip(&vars) {
                        *r = c[i];
                    }
                    e.eval(&row)
                })
                .collect();
            Ok(vec![(src.clone(), v)])
        }
        Factor::Var(n) if !is_categorical(f, t)? => Ok(vec![(n.clone(), t.numeric(n)?.to_vec())]),
        Factor::Var(n) | Factor::Category(n) => {
            let factor = t.factor(n)?;
            if factor.levels.len() < 2 {
                return Err(StatError::invalid(tf!("«{}» tiene una sola categoría y no puede usarse como predictor.", n)));
            }
            Ok(factor
                .levels
                .iter()
                .enumerate()
                .skip(usize::from(!keep_all))
                .map(|(k, level)| {
                    let v = factor
                        .codes
                        .iter()
                        .map(|c| c.map_or(f64::NAN, |c| f64::from(u8::from(c == k))))
                        .collect();
                    (format!("{n}[{level}]"), v)
                })
                .collect())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table() -> Table {
        Table::new(vec![
            Column::numeric("y", vec![1.0, 2.0, 3.0, 4.0, 5.0, 7.0, 6.0, f64::NAN]),
            Column::numeric("x", vec![1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0]),
            Column::text("g", &["a", "b", "c", "a", "b", "c", "a", "b"].map(Some)),
        ])
    }

    fn names(f: &str) -> Vec<String> {
        Formula::parse(f).unwrap().design(&table()).unwrap().names
    }

    #[test]
    fn builds_terms() {
        assert_eq!(names("y ~ x + I(x^2) + C(g)"), [t!("(Intercepto)"), "x", "x^2", "g[b]", "g[c]"]);
        assert_eq!(names("y ~ x*g - 1"), ["x", "g[a]", "g[b]", "g[c]", "x:g[b]", "x:g[c]"]);
        assert_eq!(names("log(y) ~ x:g"), [t!("(Intercepto)"), "x:g[b]", "x:g[c]"]);
        assert_eq!(names("y ~ 1"), [t!("(Intercepto)")]);
    }

    #[test]
    fn values_and_missing_rows() {
        let d = Formula::parse("y ~ I(x^2) + g").unwrap().design(&table()).unwrap();
        assert_eq!(d.rows, [0, 1, 2, 3, 4, 5, 6]);
        assert_eq!((d.x[(2, 1)], d.x[(1, 2)], d.x[(1, 3)]), (9.0, 1.0, 0.0));
        assert_eq!(Formula::parse("log(y) ~ x + C(g)").unwrap().variables().unwrap(), ["g", "x", "y"]);
    }

    #[test]
    fn reports_errors() {
        for f in ["y", "y ~ x ~ z", "y ~ x +", "y ~ x - z", "y ~ a b", "y ~ I(x", "y ~ 0", "y ~ foo(x)"] {
            assert!(Formula::parse(f).is_err(), "{f}");
        }
        assert!(Formula::parse("y ~ nope").unwrap().design(&table()).is_err());
        assert!(Formula::parse("g ~ x").unwrap().design(&table()).is_err());
    }
}
