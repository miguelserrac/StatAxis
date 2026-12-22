//! Import of `.lp` (CPLEX syntax) and `.mps` (fixed or free) models.

use stataxis_core::{t, tf};
use crate::problem::{ConstraintSpec, LinearParams, Relation, Sense, VariableKind, VariableSpec};
use stataxis_core::{Result, StatError};
use std::collections::{BTreeMap, HashMap};

/// Model under construction, shared by both formats.
#[derive(Default)]
struct Builder {
    variables: Vec<VariableSpec>,
    index: HashMap<String, usize>,
    constraints: Vec<ConstraintSpec>,
    offset: f64,
    sense: Sense,
}

impl Builder {
    fn variable(&mut self, name: &str) -> &mut VariableSpec {
        let i = *self.index.entry(name.to_string()).or_insert_with(|| {
            self.variables.push(VariableSpec { name: name.into(), ..Default::default() });
            self.variables.len() - 1
        });
        &mut self.variables[i]
    }

    fn row(&mut self, name: String, terms: &[(String, f64)], relation: Relation, rhs: f64) {
        let mut map = BTreeMap::new();
        for (n, a) in terms {
            self.variable(n);
            *map.entry(n.clone()).or_insert(0.0) += a;
        }
        self.constraints.push(ConstraintSpec { name, expression: String::new(), terms: map, relation, rhs });
    }

    fn finish(self) -> Result<LinearParams> {
        if self.variables.is_empty() {
            return Err(StatError::Parse(t!("el archivo no define ninguna variable.").into()));
        }
        Ok(LinearParams {
            sense: self.sense,
            objective: if self.offset == 0.0 { String::new() } else { self.offset.to_string() },
            variables: self.variables,
            constraints: self.constraints,
            ..Default::default()
        })
    }
}

/// Reads a model choosing the format by extension.
pub fn import(path: &str) -> Result<LinearParams> {
    let lower = path.to_lowercase();
    let mps = lower.ends_with(".mps");
    if !mps && !lower.ends_with(".lp") {
        return Err(StatError::invalid(t!("Solo se pueden importar modelos .lp y .mps.")));
    }
    let meta = std::fs::metadata(path).map_err(|e| StatError::io(path, e))?;
    if meta.len() > 64 * 1024 * 1024 {
        return Err(StatError::invalid(t!("El modelo supera los 64 MB.")));
    }
    let bytes = std::fs::read(path).map_err(|e| StatError::io(path, e))?;
    let text = String::from_utf8_lossy(&bytes);
    if mps { parse_mps(&text) } else { parse_lp(&text) }
}

// ---------------------------------------------------------------------- LP

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Num(f64),
    Name(String),
    Plus,
    Minus,
    Colon,
    Rel(Relation),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Part {
    Objective,
    Rows,
    Bounds,
    General,
    Binary,
    End,
}

fn section(line: &str) -> Option<(Part, Option<Sense>)> {
    let l = line.trim().to_lowercase();
    Some(match l.split_whitespace().collect::<Vec<_>>().join(" ").as_str() {
        "maximize" | "maximise" | "maximum" | "max" => (Part::Objective, Some(Sense::Maximize)),
        "minimize" | "minimise" | "minimum" | "min" => (Part::Objective, Some(Sense::Minimize)),
        "subject to" | "such that" | "st" | "s.t." | "st." => (Part::Rows, None),
        "bounds" | "bound" => (Part::Bounds, None),
        "general" | "generals" | "gen" | "integer" | "integers" | "int" => (Part::General, None),
        "binary" | "binaries" | "bin" => (Part::Binary, None),
        "end" => (Part::End, None),
        _ => return None,
    })
}

fn lex(line: &str, n: usize) -> Result<Vec<Tok>> {
    let c: Vec<char> = line.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    let stop = |c: char| c.is_whitespace() || matches!(c, '+' | '-' | '<' | '>' | '=' | ':' | '*' | '[' | ']' | '^');
    while i < c.len() {
        match c[i] {
            ch if ch.is_whitespace() => i += 1,
            '+' => { out.push(Tok::Plus); i += 1 }
            '-' => { out.push(Tok::Minus); i += 1 }
            ':' => { out.push(Tok::Colon); i += 1 }
            '*' => i += 1,
            '<' | '>' | '=' => {
                let mut r = match c[i] { '<' => Relation::Le, '>' => Relation::Ge, _ => Relation::Eq };
                i += 1;
                if let Some(next @ ('=' | '<' | '>')) = c.get(i) {
                    if r == Relation::Eq {
                        r = match next { '<' => Relation::Le, '>' => Relation::Ge, _ => Relation::Eq };
                    }
                    i += 1;
                }
                out.push(Tok::Rel(r));
            }
            '[' | ']' | '^' => return Err(StatError::Parse(tf!("línea {}: los términos cuadráticos no están admitidos.", n))),
            ch if ch.is_ascii_digit() || ch == '.' => {
                let start = i;
                while i < c.len() && (c[i].is_ascii_digit() || c[i] == '.') {
                    i += 1;
                }
                if matches!(c.get(i), Some('e' | 'E')) {
                    let j = i + 1 + usize::from(matches!(c.get(i + 1), Some('+' | '-')));
                    if c.get(j).is_some_and(char::is_ascii_digit) {
                        i = j;
                        while i < c.len() && c[i].is_ascii_digit() {
                            i += 1;
                        }
                    }
                }
                let t: String = c[start..i].iter().collect();
                out.push(Tok::Num(t.parse().map_err(|_| StatError::Parse(tf!("línea {}: número «{}» no válido.", n, t)))?));
            }
            _ => {
                let start = i;
                while i < c.len() && !stop(c[i]) {
                    i += 1;
                }
                let t: String = c[start..i].iter().collect();
                out.push(match t.to_lowercase().as_str() {
                    "inf" | "infinity" => Tok::Num(f64::INFINITY),
                    _ => Tok::Name(t),
                });
            }
        }
    }
    Ok(out)
}

struct Cursor {
    t: Vec<Tok>,
    i: usize,
}

impl Cursor {
    fn peek(&self) -> Option<&Tok> {
        self.t.get(self.i)
    }
    fn eat(&mut self, t: &Tok) -> bool {
        let hit = self.peek() == Some(t);
        self.i += usize::from(hit);
        hit
    }
    fn label(&mut self) -> Option<String> {
        if let (Some(Tok::Name(n)), Some(Tok::Colon)) = (self.t.get(self.i), self.t.get(self.i + 1)) {
            let n = n.clone();
            self.i += 2;
            return Some(n);
        }
        None
    }
    fn relation(&mut self) -> Option<Relation> {
        let Some(Tok::Rel(r)) = self.peek() else { return None };
        let r = *r;
        self.i += 1;
        Some(r)
    }
    fn number(&mut self) -> Result<f64> {
        let mut sign = 1.0;
        while let Some(t @ (Tok::Plus | Tok::Minus)) = self.peek() {
            if *t == Tok::Minus {
                sign = -sign;
            }
            self.i += 1;
        }
        match self.peek() {
            Some(Tok::Num(v)) => {
                let v = *v;
                self.i += 1;
                Ok(sign * v)
            }
            _ => Err(StatError::Parse(t!("se esperaba un número tras la comparación.").into())),
        }
    }
    /// Terms and constant up to a relation, a label or the end.
    fn expression(&mut self) -> (Vec<(String, f64)>, f64) {
        let (mut terms, mut constant) = (Vec::new(), 0.0);
        loop {
            let start = self.i;
            let mut sign = 1.0;
            while let Some(t @ (Tok::Plus | Tok::Minus)) = self.peek() {
                if *t == Tok::Minus {
                    sign = -sign;
                }
                self.i += 1;
            }
            let labelled = matches!(self.t.get(self.i + 1), Some(Tok::Colon));
            match self.peek().cloned() {
                Some(Tok::Num(v)) => {
                    self.i += 1;
                    match self.peek().cloned() {
                        Some(Tok::Name(n)) if !matches!(self.t.get(self.i + 1), Some(Tok::Colon)) => {
                            self.i += 1;
                            terms.push((n, sign * v));
                        }
                        _ => constant += sign * v,
                    }
                }
                Some(Tok::Name(n)) if !labelled => {
                    self.i += 1;
                    terms.push((n, sign));
                }
                _ => {
                    self.i = start;
                    return (terms, constant);
                }
            }
        }
    }
}

pub fn parse_lp(text: &str) -> Result<LinearParams> {
    let mut b = Builder { sense: Sense::Minimize, ..Default::default() };
    let mut parts: Vec<(Part, Vec<Tok>)> = Vec::new();
    for (i, raw) in text.lines().enumerate() {
        let mut line = raw.split('\\').next().unwrap_or("").to_string();
        // `Maximize obj: ...` and `Subject To c1: ...` may share a line.
        if let Some((p, s)) = section(&line) {
            if let Some(s) = s {
                b.sense = s;
            }
            parts.push((p, vec![]));
            continue;
        }
        let lower = line.trim().to_lowercase();
        for (word, part, sense) in [
            ("maximize ", Part::Objective, Some(Sense::Maximize)),
            ("minimize ", Part::Objective, Some(Sense::Minimize)),
            ("subject to ", Part::Rows, None),
        ] {
            if lower.starts_with(word) {
                b.sense = sense.unwrap_or(b.sense);
                parts.push((part, vec![]));
                line = line.trim()[word.len()..].to_string();
                break;
            }
        }
        if line.trim().is_empty() {
            continue;
        }
        let tokens = lex(&line, i + 1)?;
        match parts.last_mut() {
            Some((Part::End, _)) => break,
            // One statement per line, so the end of line matters here.
            Some((Part::Bounds, _)) => parts.push((Part::Bounds, tokens)),
            Some((_, t)) => t.extend(tokens),
            None => return Err(StatError::Parse(t!("el archivo .lp debe empezar por Maximize o Minimize.").into())),
        }
    }
    if parts.first().map(|p| p.0) != Some(Part::Objective) {
        return Err(StatError::Parse(t!("el archivo .lp debe empezar por Maximize o Minimize.").into()));
    }
    for (part, t) in parts {
        let mut c = Cursor { t, i: 0 };
        match part {
            Part::Objective => {
                c.label();
                let (terms, constant) = c.expression();
                if c.peek().is_some() {
                    return Err(StatError::Parse(t!("la función objetivo no es una expresión lineal.").into()));
                }
                for (n, a) in terms {
                    b.variable(&n).cost += a;
                }
                b.offset += constant;
            }
            Part::Rows => {
                while c.peek().is_some() {
                    let name = c.label().unwrap_or_else(|| format!("R{}", b.constraints.len() + 1));
                    let (left, k) = c.expression();
                    let r = c.relation().ok_or_else(|| StatError::Parse(tf!("la restricción «{}» no tiene comparación.", name)))?;
                    if left.is_empty() {
                        // Range: `low <= expression <= high`.
                        let (terms, k2) = c.expression();
                        if terms.is_empty() {
                            return Err(StatError::Parse(tf!("la restricción «{}» no contiene variables.", name)));
                        }
                        b.row(name.clone(), &terms, r.flipped(), k - k2);
                        if let Some(r) = c.relation() {
                            let v = c.number()?;
                            b.row(format!("{name}_2"), &terms, r, v - k2);
                        }
                    } else {
                        let v = c.number()?;
                        b.row(name, &left, r, v - k);
                    }
                }
            }
            Part::Bounds => bound(&mut b, &mut c)?,
            Part::General | Part::Binary => {
                for t in c.t {
                    if let Tok::Name(n) = t {
                        b.variable(&n).kind = if part == Part::Binary { VariableKind::Binary } else { VariableKind::Integer };
                    }
                }
            }
            Part::End => {}
        }
    }
    b.finish()
}

fn bound(b: &mut Builder, c: &mut Cursor) -> Result<()> {
    if c.peek().is_none() {
        return Ok(());
    }
    let mut set = |name: &str, r: Relation, v: f64| {
        let x = b.variable(name);
        let low = |x: &mut VariableSpec, v: f64| {
            x.free = v == f64::NEG_INFINITY;
            x.lower = v.is_finite().then_some(v);
        };
        match r {
            Relation::Le => {
                x.upper = v.is_finite().then_some(v);
                // A negative upper bound with the default lower one means free.
                if v < 0.0 && x.lower.is_none() {
                    x.free = true;
                }
            }
            Relation::Ge => low(x, v),
            Relation::Eq => {
                low(x, v);
                x.upper = Some(v);
            }
        }
    };
    let wrong = || StatError::Parse(t!("hay una cota que no se entiende en la sección Bounds.").to_string());
    if let Some(Tok::Name(n)) = c.peek().cloned() {
        c.i += 1;
        if let Some(Tok::Name(w)) = c.peek() {
            if w.eq_ignore_ascii_case("free") {
                set(&n, Relation::Ge, f64::NEG_INFINITY);
                return Ok(());
            }
        }
        let r = c.relation().ok_or_else(wrong)?;
        let v = c.number()?;
        set(&n, r, v);
        return Ok(());
    }
    let v = c.number()?;
    let r = c.relation().ok_or_else(wrong)?;
    let Some(Tok::Name(n)) = c.peek().cloned() else { return Err(wrong()) };
    c.i += 1;
    set(&n, r.flipped(), v);
    if let Some(r) = c.relation() {
        let v = c.number()?;
        set(&n, r, v);
    }
    if c.eat(&Tok::Colon) || c.peek().is_some() {
        return Err(wrong());
    }
    Ok(())
}

// --------------------------------------------------------------------- MPS

pub fn parse_mps(text: &str) -> Result<LinearParams> {
    let mut b = Builder { sense: Sense::Minimize, ..Default::default() };
    let mut state = String::new();
    let mut objective: Option<String> = None;
    let mut ignored = Vec::new();
    // name -> (relation, terms, rhs, range)
    let mut order: Vec<String> = Vec::new();
    let mut rows: HashMap<String, (Relation, Vec<(String, f64)>, f64, Option<f64>)> = HashMap::new();
    let mut integer = false;
    for (i, line) in text.lines().enumerate() {
        if line.starts_with('*') || line.trim().is_empty() {
            continue;
        }
        let f: Vec<&str> = line.split_whitespace().collect();
        let fail = |m: &str| StatError::Parse(tf!("línea {}: {}", i + 1, m));
        let number = |s: &str| s.parse::<f64>().map_err(|_| fail(&tf!("número «{}» no válido.", s)));
        if !line.starts_with([' ', '\t']) {
            state = f[0].to_uppercase();
            match state.as_str() {
                "NAME" | "ROWS" | "COLUMNS" | "RHS" | "RANGES" | "BOUNDS" | "OBJSENSE" => {}
                "ENDATA" => break,
                other => return Err(fail(&tf!("sección «{}» no admitida.", other))),
            }
            if state == "OBJSENSE" && f.len() > 1 {
                b.sense = if f[1].to_uppercase().starts_with("MAX") { Sense::Maximize } else { Sense::Minimize };
            }
            continue;
        }
        // Optional set name before the pairs in RHS, RANGES and BOUNDS.
        let pairs = |f: &[&str]| -> Vec<(String, String)> {
            let skip = f.len() % 2;
            f[skip..].chunks(2).map(|c| (c[0].to_string(), c[1].to_string())).collect()
        };
        match state.as_str() {
            "OBJSENSE" => b.sense = if f[0].to_uppercase().starts_with("MAX") { Sense::Maximize } else { Sense::Minimize },
            "ROWS" => {
                let [kind, name] = f[..] else { return Err(fail(t!("se esperaba tipo y nombre de fila."))) };
                let relation = match kind.to_uppercase().as_str() {
                    "N" => {
                        if objective.is_none() { objective = Some(name.into()) } else { ignored.push(name.to_string()) }
                        continue;
                    }
                    "L" => Relation::Le,
                    "G" => Relation::Ge,
                    "E" => Relation::Eq,
                    k => return Err(fail(&tf!("tipo de fila «{}» desconocido.", k))),
                };
                order.push(name.into());
                rows.insert(name.into(), (relation, vec![], 0.0, None));
            }
            "COLUMNS" => {
                if f.len() >= 3 && f[1].trim_matches('\'').eq_ignore_ascii_case("MARKER") {
                    integer = f[2].trim_matches('\'').eq_ignore_ascii_case("INTORG");
                    continue;
                }
                if f.len() < 3 || f.len() % 2 == 0 {
                    return Err(fail(t!("se esperaba columna, fila y valor.")));
                }
                let x = b.variable(f[0]);
                if integer {
                    x.kind = VariableKind::Integer;
                }
                for c in f[1..].chunks(2) {
                    let v = number(c[1])?;
                    if objective.as_deref() == Some(c[0]) {
                        b.variable(f[0]).cost += v;
                    } else if let Some(r) = rows.get_mut(c[0]) {
                        r.1.push((f[0].into(), v));
                    } else if !ignored.iter().any(|n| n == c[0]) {
                        return Err(fail(&tf!("la fila «{}» no existe.", c[0])));
                    }
                }
            }
            "RHS" | "RANGES" => {
                for (n, v) in pairs(&f) {
                    let v = number(&v)?;
                    if objective.as_deref() == Some(n.as_str()) {
                        b.offset = -v;
                    } else if let Some(r) = rows.get_mut(&n) {
                        if state == "RHS" { r.2 = v } else { r.3 = Some(v) }
                    } else if !ignored.contains(&n) {
                        return Err(fail(&tf!("la fila «{}» no existe.", n)));
                    }
                }
            }
            "BOUNDS" => {
                let kind = f[0].to_uppercase();
                let bare = matches!(kind.as_str(), "FR" | "MI" | "PL" | "BV");
                let (name, value) = match (&f[1..], bare) {
                    ([_, n, v], _) | ([n, v], false) => (*n, Some(number(v)?)),
                    ([_, n], true) | ([n], true) => (*n, None),
                    _ => return Err(fail(t!("cota incompleta."))),
                };
                if !b.index.contains_key(name) {
                    return Err(fail(&tf!("la columna «{}» no existe.", name)));
                }
                let x = b.variable(name);
                match (kind.as_str(), value) {
                    ("UP" | "UI", Some(v)) => {
                        if v < 0.0 && x.lower.is_none() {
                            x.free = true;
                        }
                        x.upper = Some(v);
                    }
                    ("LO" | "LI", Some(v)) => x.lower = Some(v),
                    ("FX", Some(v)) => (x.lower, x.upper) = (Some(v), Some(v)),
                    ("FR", _) => (x.free, x.lower, x.upper) = (true, None, None),
                    ("MI", _) => (x.free, x.lower) = (true, None),
                    ("PL", _) => x.upper = None,
                    ("BV", _) => x.kind = VariableKind::Binary,
                    _ => return Err(fail(&tf!("tipo de cota «{}» no admitido.", kind))),
                }
                if matches!(kind.as_str(), "UI" | "LI") {
                    x.kind = VariableKind::Integer;
                }
            }
            _ => {}
        }
    }
    if objective.is_none() {
        return Err(StatError::Parse(t!("el archivo .mps no define la fila objetivo (tipo N).").into()));
    }
    for name in order {
        let Some((relation, terms, rhs, range)) = rows.remove(&name) else { continue };
        if terms.is_empty() {
            continue;
        }
        match range {
            None => b.row(name, &terms, relation, rhs),
            Some(r) => {
                let (lo, hi) = match relation {
                    Relation::Le => (rhs - r.abs(), rhs),
                    Relation::Ge => (rhs, rhs + r.abs()),
                    Relation::Eq if r < 0.0 => (rhs + r, rhs),
                    Relation::Eq => (rhs, rhs + r),
                };
                b.row(format!("{name}_min"), &terms, Relation::Ge, lo);
                b.row(format!("{name}_max"), &terms, Relation::Le, hi);
            }
        }
    }
    b.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::problem::compile;

    const LP: &str = "\\ Ejemplo\nMaximize\n obj: x1 + 2 x2 + 3 x3 + x4\nSubject To\n c1: - x1 + x2 + x3 + 10 x4 <= 20\n c2: x1 - 3 x2 + x3\n   <= 30\n c3: x2 - 3.5 x4 = 0\n -5 <= x1 - x3 <= 8\nBounds\n 0 <= x1 <= 40\n 2 <= x4 <= 3\n x2 >= -1\n x3 free\nGeneral\n x4\nEnd\n";

    #[test]
    fn reads_lp() {
        let p = parse_lp(LP).unwrap();
        assert_eq!(p.sense, Sense::Maximize);
        let m = compile(&p, None).unwrap();
        let v = |n: &str| m.variables.iter().find(|v| v.name == n).unwrap().clone();
        assert_eq!((v("x1").upper, v("x2").lower, v("x3").lower, v("x4").integer), (40.0, -1.0, f64::NEG_INFINITY, true));
        assert_eq!(m.rows.len(), 5);
        assert_eq!((m.rows[1].terms.len(), m.rows[1].rhs), (3, 30.0));
        assert_eq!((m.rows[3].relation, m.rows[3].rhs, m.rows[4].relation, m.rows[4].rhs), (Relation::Ge, -5.0, Relation::Le, 8.0));
        for bad in ["x + y", "Maximize\n x\nSubject To\n x + y\nEnd", "Minimize\n [ x^2 ]\nEnd", "Maximize\n\nEnd"] {
            assert!(parse_lp(bad).is_err(), "{bad}");
        }
    }

    const MPS: &str = "NAME          EJEMPLO\nROWS\n N  COSTE\n L  LIM1\n G  LIM2\n E  IGUAL\nCOLUMNS\n    X  COSTE  1.0  LIM1  1.0\n    X  LIM2  1.0\n    MARKER  'MARKER'  'INTORG'\n    Y  COSTE  2.0  LIM1  1.0\n    Y  IGUAL  -1.0\n    MARKER  'MARKER'  'INTEND'\n    Z  COSTE  -1.0  IGUAL  1.0\nRHS\n    RHS  LIM1  4.0  LIM2  1.0\n    RHS  IGUAL  7.0\nRANGES\n    RNG  LIM1  2.5\nBOUNDS\n UP BND  X  4.0\n LO BND  Y  -1.0\n UP BND  Y  1.0\n FR BND  Z\nENDATA\n";

    #[test]
    fn reads_mps() {
        let m = compile(&parse_mps(MPS).unwrap(), None).unwrap();
        assert_eq!(m.sense, Sense::Minimize);
        assert_eq!(m.variables.iter().map(|v| (v.lower, v.upper, v.integer)).collect::<Vec<_>>(), [(0.0, 4.0, false), (-1.0, 1.0, true), (f64::NEG_INFINITY, f64::INFINITY, false)]);
        assert_eq!(m.rows.iter().map(|r| (r.name.as_str(), r.rhs)).collect::<Vec<_>>(), [("LIM1_min", 1.5), ("LIM1_max", 4.0), ("LIM2", 1.0), ("IGUAL", 7.0)]);
        assert!(parse_mps("ROWS\n L  A\nENDATA").is_err());
        assert!(parse_mps(&MPS.replace("LIM2  1.0\n    MARKER", "NADA  1.0\n    MARKER")).is_err());
        assert!(import("modelo.txt").is_err() && import("/no/existe.lp").is_err());
    }
}
