//! Safe, deterministic expression language.
//!
//! Expressions are parsed into an AST whose variables are resolved to slots,
//! so evaluation performs no lookups, no allocation of names and no I/O.

use crate::{Result, StatError};

/// Function callable from an expression.
#[derive(Clone, Copy)]
pub struct FunctionDef {
    pub name: &'static str,
    pub min_args: usize,
    pub max_args: usize,
    pub signature: &'static str,
    pub eval: fn(&[f64]) -> f64,
}

const VARIADIC: usize = 10_000;

fn truth(v: bool) -> f64 {
    f64::from(u8::from(v))
}

/// Mathematical functions available everywhere.
pub const MATH_FUNCTIONS: &[FunctionDef] = &[
    FunctionDef { name: "min", min_args: 1, max_args: VARIADIC, signature: "min(a, b, …)", eval: |a| a.iter().copied().fold(f64::INFINITY, f64::min) },
    FunctionDef { name: "max", min_args: 1, max_args: VARIADIC, signature: "max(a, b, …)", eval: |a| a.iter().copied().fold(f64::NEG_INFINITY, f64::max) },
    FunctionDef { name: "sum", min_args: 1, max_args: VARIADIC, signature: "sum(a, b, …)", eval: |a| a.iter().sum() },
    FunctionDef { name: "mean", min_args: 1, max_args: VARIADIC, signature: "mean(a, b, …)", eval: |a| a.iter().sum::<f64>() / a.len() as f64 },
    FunctionDef { name: "abs", min_args: 1, max_args: 1, signature: "abs(x)", eval: |a| a[0].abs() },
    FunctionDef { name: "sqrt", min_args: 1, max_args: 1, signature: "sqrt(x)", eval: |a| a[0].sqrt() },
    FunctionDef { name: "log", min_args: 1, max_args: 2, signature: "log(x[, base])", eval: |a| if a.len() == 2 { a[0].ln() / a[1].ln() } else { a[0].ln() } },
    FunctionDef { name: "log10", min_args: 1, max_args: 1, signature: "log10(x)", eval: |a| a[0].log10() },
    FunctionDef { name: "exp", min_args: 1, max_args: 1, signature: "exp(x)", eval: |a| a[0].exp() },
    FunctionDef { name: "pow", min_args: 2, max_args: 2, signature: "pow(x, n)", eval: |a| a[0].powf(a[1]) },
    FunctionDef { name: "clamp", min_args: 3, max_args: 3, signature: "clamp(x, min, max)", eval: |a| a[0].max(a[1]).min(a[2]) },
    FunctionDef { name: "round", min_args: 1, max_args: 2, signature: "round(x[, decimales])", eval: |a| { let k = 10f64.powi(a.get(1).copied().unwrap_or(0.0) as i32); (a[0] * k).round() / k } },
    FunctionDef { name: "floor", min_args: 1, max_args: 1, signature: "floor(x)", eval: |a| a[0].floor() },
    FunctionDef { name: "ceil", min_args: 1, max_args: 1, signature: "ceil(x)", eval: |a| a[0].ceil() },
    FunctionDef { name: "if", min_args: 3, max_args: 3, signature: "if(condición, sí, no)", eval: |a| if a[0] != 0.0 { a[1] } else { a[2] } },
    FunctionDef { name: "and", min_args: 1, max_args: VARIADIC, signature: "and(a, b, …)", eval: |a| truth(a.iter().all(|v| *v != 0.0)) },
    FunctionDef { name: "or", min_args: 1, max_args: VARIADIC, signature: "or(a, b, …)", eval: |a| truth(a.iter().any(|v| *v != 0.0)) },
    FunctionDef { name: "not", min_args: 1, max_args: 1, signature: "not(a)", eval: |a| truth(a[0] == 0.0) },
];

#[derive(Debug, Clone, Copy, PartialEq)]
enum Op {
    Add,
    Sub,
    Mul,
    Div,
    Pow,
    Lt,
    Le,
    Gt,
    Ge,
    Eq,
    Ne,
}

#[derive(Clone)]
enum Node {
    Const(f64),
    Slot(usize),
    Neg(Box<Node>),
    Bin(Op, Box<Node>, Box<Node>),
    Call(fn(&[f64]) -> f64, Vec<Node>),
}

/// Parsed expression. Slots follow the order of [`Expression::variables`].
#[derive(Clone)]
pub struct Expression {
    source: String,
    root: Node,
    variables: Vec<String>,
}

impl std::fmt::Debug for Expression {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Expression({:?})", self.source)
    }
}

impl Expression {
    /// Parses with the mathematical functions only.
    pub fn parse(source: &str) -> Result<Self> {
        Self::parse_with(source, &[])
    }

    /// Parses with additional functions (for instance, financial ones).
    pub fn parse_with(source: &str, extra: &[FunctionDef]) -> Result<Self> {
        if source.chars().count() > 4_000 {
            return Err(err("la expresión es demasiado larga", 4_000));
        }
        let tokens = tokenize(source)?;
        let mut p = Parser {
            tokens,
            pos: 0,
            extra,
            variables: Vec::new(),
            depth: 0,
            end: source.chars().count() + 1,
        };
        let root = p.comparison()?;
        if let Some((_, at)) = p.tokens.get(p.pos) {
            return Err(err("sobra texto al final", *at));
        }
        Ok(Self {
            source: source.trim().to_string(),
            root,
            variables: p.variables,
        })
    }

    pub fn source(&self) -> &str {
        &self.source
    }

    /// Distinct variables in order of appearance.
    pub fn variables(&self) -> &[String] {
        &self.variables
    }

    /// Rewrites the slots so that they index a shared environment.
    pub fn bind(&self, resolve: impl Fn(&str) -> Option<usize>) -> Result<BoundExpression> {
        let map: Vec<usize> = self
            .variables
            .iter()
            .map(|v| {
                resolve(v).ok_or_else(|| {
                    StatError::invalid(format!(
                        "La expresión «{}» usa «{v}», que no está definida.",
                        self.source
                    ))
                })
            })
            .collect::<Result<_>>()?;
        Ok(BoundExpression {
            root: rebind(&self.root, &map),
        })
    }

    /// Evaluates with values in the order of [`Expression::variables`].
    pub fn eval(&self, values: &[f64]) -> f64 {
        eval(&self.root, values)
    }
}

/// Expression whose variables point to positions of an environment slice.
#[derive(Clone)]
pub struct BoundExpression {
    root: Node,
}

impl BoundExpression {
    pub fn eval(&self, env: &[f64]) -> f64 {
        eval(&self.root, env)
    }
}

fn rebind(node: &Node, map: &[usize]) -> Node {
    match node {
        Node::Const(c) => Node::Const(*c),
        Node::Slot(i) => Node::Slot(map[*i]),
        Node::Neg(a) => Node::Neg(Box::new(rebind(a, map))),
        Node::Bin(op, a, b) => Node::Bin(*op, Box::new(rebind(a, map)), Box::new(rebind(b, map))),
        Node::Call(f, args) => Node::Call(*f, args.iter().map(|a| rebind(a, map)).collect()),
    }
}

fn eval(node: &Node, env: &[f64]) -> f64 {
    match node {
        Node::Const(c) => *c,
        Node::Slot(i) => env.get(*i).copied().unwrap_or(f64::NAN),
        Node::Neg(a) => -eval(a, env),
        Node::Bin(op, a, b) => {
            let (x, y) = (eval(a, env), eval(b, env));
            match op {
                Op::Add => x + y,
                Op::Sub => x - y,
                Op::Mul => x * y,
                Op::Div => x / y,
                Op::Pow => x.powf(y),
                Op::Lt => truth(x < y),
                Op::Le => truth(x <= y),
                Op::Gt => truth(x > y),
                Op::Ge => truth(x >= y),
                Op::Eq => truth(x == y),
                Op::Ne => truth(x != y),
            }
        }
        Node::Call(f, args) => {
            const INLINE: usize = 16;
            if args.len() <= INLINE {
                let mut buf = [0.0; INLINE];
                for (b, a) in buf.iter_mut().zip(args) {
                    *b = eval(a, env);
                }
                f(&buf[..args.len()])
            } else {
                f(&args.iter().map(|a| eval(a, env)).collect::<Vec<_>>())
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Num(f64),
    Ident(String),
    Op(&'static str),
}

fn err(message: impl Into<String>, position: usize) -> StatError {
    StatError::Expression {
        message: message.into(),
        position,
    }
}

fn tokenize(source: &str) -> Result<Vec<(Token, usize)>> {
    let chars: Vec<char> = source.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let at = i + 1;
        if c.is_whitespace() {
            i += 1;
        } else if c.is_ascii_digit() || (c == '.' && chars.get(i + 1).is_some_and(char::is_ascii_digit)) {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.') {
                i += 1;
            }
            if i < chars.len() && matches!(chars[i], 'e' | 'E') {
                let mut j = i + 1;
                if j < chars.len() && matches!(chars[j], '+' | '-') {
                    j += 1;
                }
                if j < chars.len() && chars[j].is_ascii_digit() {
                    i = j;
                    while i < chars.len() && chars[i].is_ascii_digit() {
                        i += 1;
                    }
                }
            }
            let text: String = chars[start..i].iter().collect();
            let value = text
                .parse()
                .map_err(|_| err(format!("número «{text}» no válido"), at))?;
            out.push((Token::Num(value), at));
        } else if c.is_alphabetic() || c == '_' {
            let start = i;
            while i < chars.len() && (chars[i].is_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            out.push((Token::Ident(chars[start..i].iter().collect()), at));
        } else if c == '`' {
            let start = i + 1;
            i = start;
            while i < chars.len() && chars[i] != '`' {
                i += 1;
            }
            if i == chars.len() {
                return Err(err("falta cerrar la comilla invertida", at));
            }
            out.push((Token::Ident(chars[start..i].iter().collect()), at));
            i += 1;
        } else {
            let two: String = chars[i..(i + 2).min(chars.len())].iter().collect();
            let op = match two.as_str() {
                "<=" => Some("<="),
                ">=" => Some(">="),
                "==" => Some("=="),
                "!=" | "<>" => Some("!="),
                "**" => Some("^"),
                _ => None,
            };
            if let Some(op) = op {
                out.push((Token::Op(op), at));
                i += 2;
                continue;
            }
            let op = match c {
                '+' => "+",
                '-' | '−' => "-",
                '*' | '×' => "*",
                '/' => "/",
                '^' => "^",
                '(' => "(",
                ')' => ")",
                ',' | ';' => ",",
                '<' => "<",
                '>' => ">",
                _ => return Err(err(format!("símbolo «{c}» no reconocido"), at)),
            };
            out.push((Token::Op(op), at));
            i += 1;
        }
    }
    Ok(out)
}

struct Parser<'a> {
    tokens: Vec<(Token, usize)>,
    pos: usize,
    extra: &'a [FunctionDef],
    variables: Vec<String>,
    depth: usize,
    end: usize,
}

impl Parser<'_> {
    fn eat(&mut self, op: &str) -> bool {
        if matches!(self.tokens.get(self.pos), Some((Token::Op(o), _)) if *o == op) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn here(&self) -> usize {
        self.tokens.get(self.pos).map_or(self.end, |t| t.1)
    }

    fn comparison(&mut self) -> Result<Node> {
        self.depth += 1;
        if self.depth > 200 {
            return Err(err("demasiados niveles de anidamiento", self.here()));
        }
        let mut left = self.sum()?;
        loop {
            let op = [("<=", Op::Le), (">=", Op::Ge), ("==", Op::Eq), ("!=", Op::Ne), ("<", Op::Lt), (">", Op::Gt)]
                .into_iter()
                .find(|(s, _)| self.eat(s));
            let Some((_, op)) = op else { break };
            left = Node::Bin(op, Box::new(left), Box::new(self.sum()?));
        }
        self.depth -= 1;
        Ok(left)
    }

    fn sum(&mut self) -> Result<Node> {
        let mut left = self.product()?;
        loop {
            let op = if self.eat("+") {
                Op::Add
            } else if self.eat("-") {
                Op::Sub
            } else {
                return Ok(left);
            };
            left = Node::Bin(op, Box::new(left), Box::new(self.product()?));
        }
    }

    fn product(&mut self) -> Result<Node> {
        let mut left = self.unary()?;
        loop {
            let op = if self.eat("*") {
                Op::Mul
            } else if self.eat("/") {
                Op::Div
            } else {
                return Ok(left);
            };
            left = Node::Bin(op, Box::new(left), Box::new(self.unary()?));
        }
    }

    fn unary(&mut self) -> Result<Node> {
        let mut negative = false;
        loop {
            if self.eat("-") {
                negative = !negative;
            } else if !self.eat("+") {
                break;
            }
        }
        let node = self.power()?;
        Ok(if negative { Node::Neg(Box::new(node)) } else { node })
    }

    fn power(&mut self) -> Result<Node> {
        let base = self.atom()?;
        if self.eat("^") {
            // Right associative, and binds tighter than a leading minus.
            let exponent = self.unary()?;
            return Ok(Node::Bin(Op::Pow, Box::new(base), Box::new(exponent)));
        }
        Ok(base)
    }

    fn atom(&mut self) -> Result<Node> {
        let at = self.here();
        let Some((token, _)) = self.tokens.get(self.pos).cloned() else {
            return Err(err("la expresión está incompleta", at));
        };
        self.pos += 1;
        match token {
            Token::Num(v) => Ok(Node::Const(v)),
            Token::Op("(") => {
                let inner = self.comparison()?;
                if !self.eat(")") {
                    return Err(err("falta un paréntesis de cierre", self.here()));
                }
                Ok(inner)
            }
            Token::Op(o) => Err(err(format!("no se esperaba «{o}»"), at)),
            Token::Ident(name) => {
                if self.eat("(") {
                    return self.call(&name, at);
                }
                match name.as_str() {
                    "pi" => return Ok(Node::Const(std::f64::consts::PI)),
                    "true" => return Ok(Node::Const(1.0)),
                    "false" => return Ok(Node::Const(0.0)),
                    _ => {}
                }
                let slot = self.variables.iter().position(|v| *v == name).unwrap_or_else(|| {
                    self.variables.push(name);
                    self.variables.len() - 1
                });
                Ok(Node::Slot(slot))
            }
        }
    }

    fn call(&mut self, name: &str, at: usize) -> Result<Node> {
        let lower = name.to_lowercase();
        let def = MATH_FUNCTIONS
            .iter()
            .chain(self.extra)
            .find(|f| f.name == lower)
            .copied()
            .ok_or_else(|| err(format!("función «{name}» desconocida"), at))?;
        let mut args = Vec::new();
        if !self.eat(")") {
            loop {
                args.push(self.comparison()?);
                if self.eat(")") {
                    break;
                }
                if !self.eat(",") {
                    return Err(err("se esperaba «,» o «)»", self.here()));
                }
            }
        }
        if args.len() < def.min_args || args.len() > def.max_args {
            return Err(err(
                format!("número de argumentos incorrecto; uso: {}", def.signature),
                at,
            ));
        }
        Ok(Node::Call(def.eval, args))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn value(s: &str) -> f64 {
        Expression::parse(s).unwrap().eval(&[])
    }

    #[test]
    fn precedence_and_functions() {
        assert_eq!(value("2 + 3 * 4"), 14.0);
        assert_eq!(value("-2^2"), -4.0);
        assert_eq!(value("2^3^2"), 512.0);
        assert_eq!(value("2^-1"), 0.5);
        assert_eq!(value("(1 + 2) * -3"), -9.0);
        assert_eq!(value("if(3 > 2, 10, 20)"), 10.0);
        assert_eq!(value("clamp(15, 0, 10) + max(1, 2, 3)"), 13.0);
        assert_eq!(value("1.5e3"), 1500.0);
        assert!((value("log(8, 2)") - 3.0).abs() < 1e-12);
        assert_eq!(value("round(3.14159, 2)"), 3.14);
    }

    #[test]
    fn variables_are_resolved_to_slots() {
        let e = Expression::parse("precio * `unidades vendidas` - coste_año * precio").unwrap();
        assert_eq!(e.variables(), ["precio", "unidades vendidas", "coste_año"]);
        assert_eq!(e.eval(&[10.0, 5.0, 2.0]), 30.0);
        let b = e
            .bind(|v| ["coste_año", "precio", "unidades vendidas"].iter().position(|x| *x == v))
            .unwrap();
        assert_eq!(b.eval(&[2.0, 10.0, 5.0]), 30.0);
        assert!(e.bind(|_| None).is_err());
    }

    #[test]
    fn errors_have_position() {
        for (s, pos) in [("2 +", 4), ("2 $ 3", 3), ("foo(1)", 1), ("(1 + 2", 7), ("1 2", 3)] {
            match Expression::parse(s) {
                Err(StatError::Expression { position, .. }) => assert_eq!(position, pos, "{s}"),
                other => panic!("{s}: {other:?}"),
            }
        }
        assert!(Expression::parse(&"(".repeat(5000)).is_err());
        assert!(Expression::parse(&"-".repeat(5000)).is_err());
    }
}
