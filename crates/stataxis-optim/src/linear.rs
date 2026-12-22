//! Parser of readable linear expressions: `2*mesas + 3 sillas <= madera`.

use stataxis_core::{t, tf};
use crate::problem::Relation;
use stataxis_core::{Result, StatError};
use std::collections::BTreeMap;

/// Linear combination keeping the order of appearance of its variables.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LinearExpr {
    pub terms: Vec<(String, f64)>,
    pub constant: f64,
}

impl LinearExpr {
    fn scaled(mut self, k: f64) -> Self {
        self.terms.iter_mut().for_each(|t| t.1 *= k);
        self.constant *= k;
        self
    }

    /// Merges repeated variables.
    fn normalized(self) -> Self {
        let mut index = BTreeMap::new();
        let mut terms: Vec<(String, f64)> = Vec::new();
        for (n, c) in self.terms {
            match index.get(&n) {
                Some(i) => {
                    let i: usize = *i;
                    terms[i].1 += c;
                }
                None => {
                    index.insert(n.clone(), terms.len());
                    terms.push((n, c));
                }
            }
        }
        Self { terms, constant: self.constant }
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Num(f64),
    Name(String),
    Sym(char),
    Rel(Relation),
}

fn bad(source: &str, message: impl std::fmt::Display) -> StatError {
    StatError::invalid(tf!("Expresión lineal «{}»: {}", source.trim(), message))
}

fn tokenize(s: &str) -> Result<Vec<Tok>> {
    let c: Vec<char> = s.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < c.len() {
        let ch = c[i];
        if ch.is_whitespace() {
            i += 1;
        } else if ch.is_ascii_digit() || (ch == '.' && c.get(i + 1).is_some_and(char::is_ascii_digit)) {
            let start = i;
            while i < c.len() && (c[i].is_ascii_digit() || c[i] == '.') {
                i += 1;
            }
            if i < c.len() && matches!(c[i], 'e' | 'E') {
                let j = i + 1 + usize::from(matches!(c.get(i + 1), Some('+' | '-')));
                if c.get(j).is_some_and(char::is_ascii_digit) {
                    i = j;
                    while i < c.len() && c[i].is_ascii_digit() {
                        i += 1;
                    }
                }
            }
            let text: String = c[start..i].iter().collect();
            out.push(Tok::Num(text.parse().map_err(|_| bad(s, tf!("número «{}» no válido.", text)))?));
        } else if ch.is_alphabetic() || ch == '_' {
            let start = i;
            while i < c.len() && (c[i].is_alphanumeric() || matches!(c[i], '_' | '.')) {
                i += 1;
            }
            out.push(Tok::Name(c[start..i].iter().collect()));
        } else if ch == '`' {
            let start = i + 1;
            i = start;
            while i < c.len() && c[i] != '`' {
                i += 1;
            }
            if i >= c.len() {
                return Err(bad(s, t!("falta cerrar la comilla invertida.")));
            }
            out.push(Tok::Name(c[start..i].iter().collect()));
            i += 1;
        } else {
            let next = c.get(i + 1).copied();
            let (tok, len) = match (ch, next) {
                ('<', Some('=')) => (Tok::Rel(Relation::Le), 2),
                ('>', Some('=')) => (Tok::Rel(Relation::Ge), 2),
                ('=', Some('=')) => (Tok::Rel(Relation::Eq), 2),
                ('<' | '≤', _) => (Tok::Rel(Relation::Le), 1),
                ('>' | '≥', _) => (Tok::Rel(Relation::Ge), 1),
                ('=', _) => (Tok::Rel(Relation::Eq), 1),
                ('−', _) => (Tok::Sym('-'), 1),
                ('×' | '·', _) => (Tok::Sym('*'), 1),
                ('+' | '-' | '*' | '/' | '(' | ')', _) => (Tok::Sym(ch), 1),
                _ => return Err(bad(s, tf!("símbolo «{}» no reconocido.", ch))),
            };
            out.push(tok);
            i += len;
        }
    }
    Ok(out)
}

struct Parser<'a> {
    source: &'a str,
    tokens: Vec<Tok>,
    pos: usize,
    parameters: &'a BTreeMap<String, f64>,
    depth: usize,
}

impl Parser<'_> {
    fn eat(&mut self, c: char) -> bool {
        let hit = self.tokens.get(self.pos) == Some(&Tok::Sym(c));
        self.pos += usize::from(hit);
        hit
    }

    fn sum(&mut self) -> Result<LinearExpr> {
        self.depth += 1;
        if self.depth > 100 {
            return Err(bad(self.source, t!("demasiados paréntesis.")));
        }
        let mut acc = self.product()?;
        loop {
            let sign = if self.eat('+') {
                1.0
            } else if self.eat('-') {
                -1.0
            } else {
                break;
            };
            let t = self.product()?.scaled(sign);
            acc.terms.extend(t.terms);
            acc.constant += t.constant;
        }
        self.depth -= 1;
        Ok(acc)
    }

    fn product(&mut self) -> Result<LinearExpr> {
        let mut acc = self.unary()?;
        loop {
            // `2 x` and `2(x + y)` are accepted as products.
            let implicit = matches!(self.tokens.get(self.pos), Some(Tok::Name(_) | Tok::Num(_)) | Some(Tok::Sym('(')));
            if self.eat('*') || implicit {
                let right = self.unary()?;
                acc = if acc.terms.is_empty() {
                    right.scaled(acc.constant)
                } else if right.terms.is_empty() {
                    acc.scaled(right.constant)
                } else {
                    return Err(bad(self.source, t!("no es lineal: multiplica dos variables.")));
                };
            } else if self.eat('/') {
                let right = self.unary()?;
                if !right.terms.is_empty() || right.constant == 0.0 {
                    return Err(bad(self.source, t!("solo se puede dividir por un número distinto de cero.")));
                }
                acc = acc.scaled(1.0 / right.constant);
            } else {
                return Ok(acc);
            }
        }
    }

    fn unary(&mut self) -> Result<LinearExpr> {
        let mut sign = 1.0;
        loop {
            if self.eat('-') {
                sign = -sign;
            } else if !self.eat('+') {
                break;
            }
        }
        let token = self.tokens.get(self.pos).cloned();
        self.pos += 1;
        let e = match token {
            Some(Tok::Num(v)) => LinearExpr { terms: vec![], constant: v },
            Some(Tok::Name(n)) => match self.parameters.get(&n) {
                Some(v) => LinearExpr { terms: vec![], constant: *v },
                None => LinearExpr { terms: vec![(n, 1.0)], constant: 0.0 },
            },
            Some(Tok::Sym('(')) => {
                let e = self.sum()?;
                if !self.eat(')') {
                    return Err(bad(self.source, t!("falta cerrar un paréntesis.")));
                }
                e
            }
            _ => return Err(bad(self.source, t!("está incompleta."))),
        };
        Ok(e.scaled(sign))
    }
}

pub fn parse_expression(source: &str, parameters: &BTreeMap<String, f64>) -> Result<LinearExpr> {
    let mut p = Parser { source, tokens: tokenize(source)?, pos: 0, parameters, depth: 0 };
    let e = p.sum()?;
    if p.pos < p.tokens.len() {
        return Err(bad(source, t!("sobra texto al final.")));
    }
    Ok(e.normalized())
}

/// Parses `a <= b` or the double form `a <= b <= c`, moving the variables to
/// the left and the constants to the right.
pub fn parse_constraint(source: &str, parameters: &BTreeMap<String, f64>) -> Result<Vec<(LinearExpr, Relation, f64)>> {
    let mut p = Parser { source, tokens: tokenize(source)?, pos: 0, parameters, depth: 0 };
    let mut sides = vec![p.sum()?];
    let mut relations = Vec::new();
    while let Some(Tok::Rel(r)) = p.tokens.get(p.pos).cloned() {
        p.pos += 1;
        relations.push(r);
        sides.push(p.sum()?);
    }
    if p.pos < p.tokens.len() {
        return Err(bad(source, t!("sobra texto al final.")));
    }
    if relations.is_empty() || relations.len() > 2 {
        return Err(bad(source, t!("debe tener una comparación (≤, ≥ o =).")));
    }
    let mut out = Vec::new();
    for (i, r) in relations.into_iter().enumerate() {
        let right = sides[i + 1].clone().scaled(-1.0);
        let mut left = sides[i].clone();
        left.terms.extend(right.terms);
        let rhs = -(left.constant + right.constant);
        left.constant = 0.0;
        let mut left = left.normalized();
        left.terms.retain(|t| t.1 != 0.0);
        if left.terms.is_empty() {
            return Err(bad(source, t!("no contiene ninguna variable.")));
        }
        // `10 >= x` reads better as `x <= 10`.
        if left.terms.iter().all(|t| t.1 < 0.0) {
            out.push((left.scaled(-1.0), r.flipped(), -rhs));
        } else {
            out.push((left, r, rhs));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn none() -> BTreeMap<String, f64> {
        BTreeMap::new()
    }

    #[test]
    fn expressions() {
        let e = parse_expression("2*mesas + 3 sillas - (mesas - 4)/2 + 1", &none()).unwrap();
        assert_eq!(e.terms, [("mesas".to_string(), 1.5), ("sillas".to_string(), 3.0)]);
        assert_eq!(e.constant, 3.0);
        let p = BTreeMap::from([("precio".to_string(), 7.0)]);
        assert_eq!(parse_expression("precio * x", &p).unwrap().terms, [("x".to_string(), 7.0)]);
        for s in ["x*y", "x/0", "x/y", "2 +", "(x", "x $ 2", "x)"] {
            assert!(parse_expression(s, &none()).is_err(), "{s}");
        }
    }

    #[test]
    fn constraints() {
        let c = parse_constraint("x + 2 >= y + 5", &none()).unwrap();
        assert_eq!((c[0].0.terms.clone(), c[0].1, c[0].2), (vec![("x".into(), 1.0), ("y".into(), -1.0)], Relation::Ge, 3.0));
        let c = parse_constraint("1 <= x + y ≤ 10", &none()).unwrap();
        assert_eq!((c[0].1, c[0].2, c[1].1, c[1].2), (Relation::Ge, 1.0, Relation::Le, 10.0));
        assert!(parse_constraint("x + y", &none()).is_err() && parse_constraint("1 <= 2", &none()).is_err());
    }
}
