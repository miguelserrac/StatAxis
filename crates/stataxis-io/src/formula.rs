//! Typed formulas over the columns of a table: calculated columns and row
//! selections. Names of functions are accepted in Spanish and in English.
//!
//! `&` means "and" and `|` means "or", so that selections written for other
//! statistical packages (`Orden<>27&Orden<>54`) work as they are.

use crate::convert::{get, kind_of, to_epoch_ms, to_f64, to_strings, ColumnKind};
use crate::polars_err;
use crate::values::{parse_boolean, parse_date, parse_number};
use polars::prelude::{BooleanChunked, DataFrame, DataType, IntoColumn, NamedFrom, NewChunkedArray, Series, TimeUnit};
use rayon::prelude::*;
use serde::Serialize;
use stataxis_core::i18n::{local, Lang};
use stataxis_core::table::{epoch_ms, iso_date};
use stataxis_core::{t, tf, Result, StatError};
use std::cmp::Ordering;
use std::sync::Arc;

const DAY: i64 = 86_400_000;

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Null,
    Num(f64),
    Text(Arc<str>),
    Bool(bool),
    /// Milliseconds since the Unix epoch.
    Date(i64),
}
use Value::{Bool, Date, Null, Num, Text};

impl Value {
    fn num(v: f64) -> Self {
        if v.is_finite() { Num(v) } else { Null }
    }

    fn text(v: impl AsRef<str>) -> Self {
        Text(v.as_ref().into())
    }

    fn as_num(&self) -> Option<f64> {
        match self {
            Num(v) => Some(*v),
            Bool(b) => Some(f64::from(u8::from(*b))),
            Text(s) => parse_number(s, Lang::En),
            Date(ms) => Some(*ms as f64 / DAY as f64),
            Null => None,
        }
    }

    fn as_text(&self) -> Option<Arc<str>> {
        match self {
            Null => None,
            Text(s) => Some(s.clone()),
            Num(v) => Some(plain_number(*v).into()),
            Bool(b) => Some(local(if *b { t!("Sí") } else { t!("No") }).into()),
            Date(ms) => Some(iso_date(*ms).into()),
        }
    }

    fn as_bool(&self) -> Option<bool> {
        match self {
            Bool(b) => Some(*b),
            Num(v) => Some(*v != 0.0),
            Text(s) => parse_boolean(s),
            _ => None,
        }
    }

    fn as_date(&self) -> Option<i64> {
        match self {
            Date(ms) => Some(*ms),
            Text(s) => parse_date(s),
            _ => None,
        }
    }
}

fn plain_number(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e15 { format!("{}", v as i64) } else { v.to_string() }
}

/// Order between two values; none when either is missing or they do not compare.
fn compare(a: &Value, b: &Value) -> Option<Ordering> {
    match (a, b) {
        (Null, _) | (_, Null) => None,
        (Text(x), Text(y)) => Some(x.as_ref().cmp(y.as_ref())),
        (Date(_), _) | (_, Date(_)) => Some(a.as_date()?.cmp(&b.as_date()?)),
        (Bool(_), _) | (_, Bool(_)) => Some(a.as_bool()?.cmp(&b.as_bool()?)),
        _ => a.as_num()?.partial_cmp(&b.as_num()?),
    }
}

// --------------------------------------------------------------- functions

type Row = fn(&[Value]) -> Value;
type Whole = fn(Vec<Value>, &[Value]) -> Vec<Value>;
type Total = fn(Vec<f64>) -> f64;

#[derive(Clone, Copy)]
enum Body {
    /// Works on the values of one row.
    Row(Row),
    /// Needs the whole column given as first argument.
    Whole(Whole),
    /// One number per column; with several arguments, one per row.
    Total(Total),
    /// Position of the row.
    Position,
}

struct Function {
    names: &'static [&'static str],
    args: (usize, usize),
    group: Group,
    help: &'static str,
    signature: (&'static str, &'static str),
    body: Body,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Group {
    Math,
    Column,
    Text,
    Date,
    Logic,
}

const MANY: usize = 1_000;

fn num1(a: &[Value], f: fn(f64) -> f64) -> Value {
    a[0].as_num().map_or(Null, |v| Value::num(f(v)))
}
fn num2(a: &[Value], f: fn(f64, f64) -> f64) -> Value {
    match (a[0].as_num(), a[1].as_num()) {
        (Some(x), Some(y)) => Value::num(f(x, y)),
        _ => Null,
    }
}
fn text1(a: &[Value], f: fn(&str) -> String) -> Value {
    a[0].as_text().map_or(Null, |s| Value::text(f(&s)))
}
fn text2(a: &[Value], f: fn(&str, &str) -> bool) -> Value {
    match (a[0].as_text(), a[1].as_text()) {
        (Some(x), Some(y)) => Bool(f(&x, &y)),
        _ => Null,
    }
}
fn date1(a: &[Value], f: fn(i64, i64, i64, i64) -> i64) -> Value {
    a[0].as_date().map_or(Null, |ms| {
        let iso = iso_date(ms.div_euclid(DAY) * DAY);
        let mut p = iso.rsplitn(3, '-').map(|x| x.parse::<i64>().unwrap_or(0));
        let (d, m, y) = (p.next().unwrap_or(0), p.next().unwrap_or(0), p.next().unwrap_or(0));
        Num(f(y, m, d, ms) as f64)
    })
}
fn count_arg(a: &[Value], i: usize, default: f64) -> f64 {
    a.get(i).and_then(Value::as_num).unwrap_or(default)
}
fn numbers(v: &[Value]) -> Vec<f64> {
    v.iter().filter_map(Value::as_num).collect()
}
fn mean(v: &[f64]) -> f64 {
    v.iter().sum::<f64>() / v.len() as f64
}
fn variance(v: &[f64]) -> f64 {
    let m = mean(v);
    if v.len() < 2 { f64::NAN } else { v.iter().map(|x| (x - m).powi(2)).sum::<f64>() / (v.len() - 1) as f64 }
}
fn each(v: Vec<Value>, f: impl Fn(f64) -> f64) -> Vec<Value> {
    v.iter().map(|x| x.as_num().map_or(Null, |x| Value::num(f(x)))).collect()
}

/// Average rank of each value; ties share it.
fn ranks(v: Vec<Value>) -> Vec<Value> {
    let mut order: Vec<usize> = (0..v.len()).filter(|i| v[*i] != Null).collect();
    order.sort_by(|a, b| compare(&v[*a], &v[*b]).unwrap_or(Ordering::Equal));
    let mut out = vec![Null; v.len()];
    let mut i = 0;
    while i < order.len() {
        let mut j = i;
        while j + 1 < order.len() && compare(&v[order[i]], &v[order[j + 1]]) == Some(Ordering::Equal) {
            j += 1;
        }
        for k in &order[i..=j] {
            out[*k] = Num((i + j) as f64 / 2.0 + 1.0);
        }
        i = j + 1;
    }
    out
}

macro_rules! f {
    ($g:ident, [$($n:literal),+], $lo:expr, $hi:expr, $es:expr, $en:expr, $help:expr, $body:expr) => {
        Function { names: &[$($n),+], args: ($lo, $hi), group: Group::$g, signature: ($es, $en), help: $help, body: $body }
    };
}

/// The first name is the Spanish one and the second the English one.
static FUNCTIONS: &[Function] = &[
    f!(Math, ["raiz", "sqrt"], 1, 1, "raiz(x)", "sqrt(x)", t!("Raíz cuadrada"), Body::Row(|a| num1(a, f64::sqrt))),
    f!(Math, ["raiz4", "root4"], 1, 1, "raiz4(x)", "root4(x)", t!("Raíz cuarta"), Body::Row(|a| num1(a, |x| x.powf(0.25)))),
    f!(Math, ["log", "log", "ln"], 1, 2, "log(x; base)", "log(x, base)", t!("Logaritmo natural, o en la base indicada"), Body::Row(|a| if a.len() == 2 { num2(a, |x, b| x.ln() / b.ln()) } else { num1(a, f64::ln) })),
    f!(Math, ["log10", "log10"], 1, 1, "log10(x)", "log10(x)", t!("Logaritmo decimal"), Body::Row(|a| num1(a, f64::log10))),
    f!(Math, ["exp", "exp"], 1, 1, "exp(x)", "exp(x)", t!("Exponencial"), Body::Row(|a| num1(a, f64::exp))),
    f!(Math, ["abs", "abs"], 1, 1, "abs(x)", "abs(x)", t!("Valor absoluto"), Body::Row(|a| num1(a, f64::abs))),
    f!(Math, ["potencia", "pow", "power"], 2, 2, "potencia(x; n)", "pow(x, n)", t!("Potencia"), Body::Row(|a| num2(a, f64::powf))),
    f!(Math, ["boxcox", "boxcox"], 2, 2, "boxcox(x; lambda)", "boxcox(x, lambda)", t!("Transformación de Box-Cox"), Body::Row(|a| num2(a, |x, l| if l == 0.0 { x.ln() } else { (x.powf(l) - 1.0) / l }))),
    f!(Math, ["redondear", "round"], 1, 2, "redondear(x; decimales)", "round(x, digits)", t!("Redondeo"), Body::Row(|a| {
        let k = 10f64.powi(count_arg(a, 1, 0.0) as i32);
        a[0].as_num().map_or(Null, |x| Value::num((x * k).round() / k))
    })),
    f!(Math, ["suelo", "floor", "entero"], 1, 1, "suelo(x)", "floor(x)", t!("Mayor entero que no supera el valor"), Body::Row(|a| num1(a, f64::floor))),
    f!(Math, ["techo", "ceil"], 1, 1, "techo(x)", "ceil(x)", t!("Menor entero que no es inferior al valor"), Body::Row(|a| num1(a, f64::ceil))),
    f!(Math, ["resto", "mod", "residuo"], 2, 2, "resto(x; n)", "mod(x, n)", t!("Resto de la división"), Body::Row(|a| num2(a, f64::rem_euclid))),
    f!(Math, ["signo", "sign"], 1, 1, "signo(x)", "sign(x)", t!("Signo: −1, 0 o 1"), Body::Row(|a| num1(a, |x| if x == 0.0 { 0.0 } else { x.signum() }))),
    f!(Math, ["seno", "sin", "sen"], 1, 1, "seno(x)", "sin(x)", t!("Seno, en radianes"), Body::Row(|a| num1(a, f64::sin))),
    f!(Math, ["coseno", "cos"], 1, 1, "coseno(x)", "cos(x)", t!("Coseno, en radianes"), Body::Row(|a| num1(a, f64::cos))),
    f!(Math, ["limitar", "clamp"], 3, 3, "limitar(x; min; max)", "clamp(x, min, max)", t!("Recorta el valor a un intervalo"), Body::Row(|a| match (a[0].as_num(), a[1].as_num(), a[2].as_num()) {
        (Some(x), Some(lo), Some(hi)) => Num(x.max(lo).min(hi)),
        _ => Null,
    })),
    f!(Math, ["fila", "row"], 0, 0, "fila()", "row()", t!("Número de la fila"), Body::Position),
    f!(Column, ["media", "mean", "promedio", "average"], 1, MANY, "media(x)", "mean(x)", t!("Media de la columna; con varios argumentos, media de cada fila"), Body::Total(|v| mean(&v))),
    f!(Column, ["mediana", "median"], 1, MANY, "mediana(x)", "median(x)", t!("Mediana de la columna; con varios argumentos, de cada fila"), Body::Total(|v| stataxis_stats::descriptive::median(&v))),
    f!(Column, ["desvest", "sd", "std", "stdev"], 1, MANY, "desvest(x)", "sd(x)", t!("Desviación típica de la columna; con varios argumentos, de cada fila"), Body::Total(|v| variance(&v).sqrt())),
    f!(Column, ["var", "var", "varianza", "variance"], 1, MANY, "var(x)", "var(x)", t!("Varianza de la columna; con varios argumentos, de cada fila"), Body::Total(|v| variance(&v))),
    f!(Column, ["suma", "sum"], 1, MANY, "suma(x)", "sum(x)", t!("Suma de la columna; con varios argumentos, de cada fila"), Body::Total(|v| v.iter().sum())),
    f!(Column, ["min", "min"], 1, MANY, "min(x)", "min(x)", t!("Mínimo de la columna; con varios argumentos, de cada fila"), Body::Total(|v| v.iter().copied().fold(f64::NAN, f64::min))),
    f!(Column, ["max", "max"], 1, MANY, "max(x)", "max(x)", t!("Máximo de la columna; con varios argumentos, de cada fila"), Body::Total(|v| v.iter().copied().fold(f64::NAN, f64::max))),
    f!(Column, ["contar", "count"], 1, MANY, "contar(x)", "count(x)", t!("Valores que no faltan"), Body::Total(|v| v.len() as f64)),
    f!(Column, ["estandarizar", "zscore", "tipificar", "standardize"], 1, 1, "estandarizar(x)", "zscore(x)", t!("Resta la media y divide por la desviación típica"), Body::Whole(|v, _| {
        let n = numbers(&v);
        let (m, s) = (mean(&n), variance(&n).sqrt());
        each(v, |x| (x - m) / s)
    })),
    f!(Column, ["rango", "rank"], 1, 1, "rango(x)", "rank(x)", t!("Posición de cada valor ordenado; los empates comparten la media"), Body::Whole(|v, _| ranks(v))),
    f!(Column, ["retardo", "lag"], 1, 2, "retardo(x; n)", "lag(x, n)", t!("Valor de la fila anterior, o de n filas antes"), Body::Whole(|v, a| {
        let k = count_arg(a, 0, 1.0) as i64;
        (0..v.len() as i64).map(|i| usize::try_from(i - k).ok().and_then(|j| v.get(j)).cloned().unwrap_or(Null)).collect()
    })),
    f!(Column, ["diferencia", "diff"], 1, 1, "diferencia(x)", "diff(x)", t!("Diferencia con la fila anterior"), Body::Whole(|v, _| {
        (0..v.len()).map(|i| if i == 0 { Null } else { match (v[i].as_num(), v[i - 1].as_num()) { (Some(a), Some(b)) => Num(a - b), _ => Null } }).collect()
    })),
    f!(Column, ["acumulado", "cumsum"], 1, 1, "acumulado(x)", "cumsum(x)", t!("Suma acumulada"), Body::Whole(|v, _| {
        let mut s = 0.0;
        v.iter().map(|x| x.as_num().map_or(Null, |x| { s += x; Num(s) })).collect()
    })),
    f!(Text, ["concatenar", "concat", "unir"], 1, MANY, "concatenar(a; b)", "concat(a, b)", t!("Une textos"), Body::Row(|a| Value::text(a.iter().filter_map(Value::as_text).map(|s| s.to_string()).collect::<String>()))),
    f!(Text, ["mayusculas", "upper", "mayusc"], 1, 1, "mayusculas(x)", "upper(x)", t!("Pasa a mayúsculas"), Body::Row(|a| text1(a, str::to_uppercase))),
    f!(Text, ["minusculas", "lower", "minusc"], 1, 1, "minusculas(x)", "lower(x)", t!("Pasa a minúsculas"), Body::Row(|a| text1(a, str::to_lowercase))),
    f!(Text, ["recortar", "trim", "espacios"], 1, 1, "recortar(x)", "trim(x)", t!("Quita los espacios sobrantes"), Body::Row(|a| text1(a, |s| s.split_whitespace().collect::<Vec<_>>().join(" ")))),
    f!(Text, ["izquierda", "left"], 1, 2, "izquierda(x; n)", "left(x, n)", t!("Primeros caracteres"), Body::Row(|a| a[0].as_text().map_or(Null, |s| Value::text(s.chars().take(count_arg(a, 1, 1.0).max(0.0) as usize).collect::<String>())))),
    f!(Text, ["derecha", "right"], 1, 2, "derecha(x; n)", "right(x, n)", t!("Últimos caracteres"), Body::Row(|a| a[0].as_text().map_or(Null, |s| {
        let n = s.chars().count();
        Value::text(s.chars().skip(n.saturating_sub(count_arg(a, 1, 1.0).max(0.0) as usize)).collect::<String>())
    }))),
    f!(Text, ["extraer", "mid", "extrae", "substr"], 3, 3, "extraer(x; inicio; n)", "mid(x, start, n)", t!("Caracteres a partir de una posición"), Body::Row(|a| a[0].as_text().map_or(Null, |s| {
        Value::text(s.chars().skip((count_arg(a, 1, 1.0) - 1.0).max(0.0) as usize).take(count_arg(a, 2, 1.0).max(0.0) as usize).collect::<String>())
    }))),
    f!(Text, ["longitud", "len", "largo", "length"], 1, 1, "longitud(x)", "len(x)", t!("Número de caracteres"), Body::Row(|a| a[0].as_text().map_or(Null, |s| Num(s.chars().count() as f64)))),
    f!(Text, ["sustituir", "replace"], 3, 3, "sustituir(x; de; a)", "replace(x, from, to)", t!("Cambia un texto por otro"), Body::Row(|a| match (a[0].as_text(), a[1].as_text(), a[2].as_text()) {
        (Some(s), Some(from), to) if !from.is_empty() => Value::text(s.replace(from.as_ref(), to.as_deref().unwrap_or(""))),
        (Some(s), ..) => Text(s),
        _ => Null,
    })),
    f!(Text, ["parte", "split"], 3, 3, "parte(x; separador; n)", "split(x, separator, n)", t!("Trozo n al dividir por un separador"), Body::Row(|a| match (a[0].as_text(), a[1].as_text(), a[2].as_num()) {
        (Some(s), Some(sep), Some(n)) if n >= 1.0 && !sep.is_empty() => s.split(sep.as_ref()).nth(n as usize - 1).map_or(Null, |p| Value::text(p.trim())),
        _ => Null,
    })),
    f!(Text, ["contiene", "contains"], 2, 2, "contiene(x; texto)", "contains(x, text)", t!("Si aparece un texto, sin distinguir mayúsculas"), Body::Row(|a| text2(a, |x, y| x.to_lowercase().contains(&y.to_lowercase())))),
    f!(Text, ["empieza", "starts"], 2, 2, "empieza(x; texto)", "starts(x, text)", t!("Si empieza por un texto"), Body::Row(|a| text2(a, |x, y| x.starts_with(y)))),
    f!(Text, ["termina", "ends"], 2, 2, "termina(x; texto)", "ends(x, text)", t!("Si termina con un texto"), Body::Row(|a| text2(a, |x, y| x.ends_with(y)))),
    f!(Text, ["texto", "text"], 1, 1, "texto(x)", "text(x)", t!("Convierte en texto"), Body::Row(|a| a[0].as_text().map_or(Null, Text))),
    f!(Text, ["numero", "number", "valor", "value"], 1, 1, "numero(x)", "number(x)", t!("Convierte en número"), Body::Row(|a| a[0].as_num().map_or(Null, Num))),
    f!(Date, ["fecha", "date"], 1, 3, "fecha(a; m; d)", "date(y, m, d)", t!("Fecha a partir de año, mes y día, o de un texto"), Body::Row(|a| match (a[0].as_num(), a.get(1).and_then(Value::as_num), a.get(2).and_then(Value::as_num)) {
        (Some(y), Some(m), Some(d)) => parse_date(&format!("{:04}-{:02}-{:02}", y as i64, m as i64, d as i64)).map_or(Null, Date),
        _ if a.len() == 1 => a[0].as_date().map_or(Null, Date),
        _ => Null,
    })),
    f!(Date, ["ano", "year", "anyo"], 1, 1, "ano(x)", "year(x)", t!("Año de una fecha"), Body::Row(|a| date1(a, |y, _, _, _| y))),
    f!(Date, ["mes", "month"], 1, 1, "mes(x)", "month(x)", t!("Mes de una fecha"), Body::Row(|a| date1(a, |_, m, _, _| m))),
    f!(Date, ["dia", "day"], 1, 1, "dia(x)", "day(x)", t!("Día del mes"), Body::Row(|a| date1(a, |_, _, d, _| d))),
    f!(Date, ["trimestre", "quarter"], 1, 1, "trimestre(x)", "quarter(x)", t!("Trimestre del año"), Body::Row(|a| date1(a, |_, m, _, _| (m - 1) / 3 + 1))),
    f!(Date, ["diasemana", "weekday"], 1, 1, "diasemana(x)", "weekday(x)", t!("Día de la semana, del lunes (1) al domingo (7)"), Body::Row(|a| date1(a, |_, _, _, ms| (ms.div_euclid(DAY) + 3).rem_euclid(7) + 1))),
    f!(Date, ["hora", "hour"], 1, 1, "hora(x)", "hour(x)", t!("Hora de una fecha"), Body::Row(|a| date1(a, |_, _, _, ms| ms.rem_euclid(DAY) / 3_600_000))),
    f!(Logic, ["si", "if"], 3, 3, "si(condicion; a; b)", "if(condition, a, b)", t!("Un valor u otro según una condición"), Body::Row(|a| match a[0].as_bool() {
        Some(true) => a[1].clone(),
        Some(false) => a[2].clone(),
        None => Null,
    })),
    f!(Logic, ["y", "and"], 1, MANY, "y(a; b)", "and(a, b)", t!("Si se cumplen todas las condiciones"), Body::Row(|a| Bool(a.iter().all(|v| v.as_bool() == Some(true))))),
    f!(Logic, ["o", "or"], 1, MANY, "o(a; b)", "or(a, b)", t!("Si se cumple alguna condición"), Body::Row(|a| Bool(a.iter().any(|v| v.as_bool() == Some(true))))),
    f!(Logic, ["no", "not"], 1, 1, "no(a)", "not(a)", t!("Lo contrario de una condición"), Body::Row(|a| a[0].as_bool().map_or(Null, |b| Bool(!b)))),
    f!(Logic, ["vacio", "isempty", "esblanco", "isblank"], 1, 1, "vacio(x)", "isempty(x)", t!("Si falta el valor"), Body::Row(|a| Bool(a[0] == Null))),
    f!(Logic, ["sivacio", "ifempty"], 2, 2, "sivacio(x; valor)", "ifempty(x, value)", t!("Valor que sustituye a los ausentes"), Body::Row(|a| if a[0] == Null { a[1].clone() } else { a[0].clone() })),
    f!(Logic, ["entre", "between"], 3, 3, "entre(x; min; max)", "between(x, min, max)", t!("Si está dentro de un intervalo, extremos incluidos"), Body::Row(|a| match (compare(&a[0], &a[1]), compare(&a[0], &a[2])) {
        (Some(l), Some(h)) => Bool(l.is_ge() && h.is_le()),
        _ => Null,
    })),
    f!(Logic, ["esuno", "isin", "enlista"], 2, MANY, "esuno(x; a; b)", "isin(x, a, b)", t!("Si coincide con alguno de los valores"), Body::Row(|a| if a[0] == Null { Null } else { Bool(a[1..].iter().any(|v| compare(&a[0], v) == Some(Ordering::Equal))) })),
    f!(Logic, ["segun", "switch"], 3, MANY, "segun(x; v1; r1; v2; r2; otro)", "switch(x, v1, r1, v2, r2, other)", t!("Resultado que corresponde a cada valor"), Body::Row(|a| {
        for p in a[1..].chunks(2) {
            match p {
                [v, r] if compare(&a[0], v) == Some(Ordering::Equal) => return r.clone(),
                [other] => return other.clone(),
                _ => {}
            }
        }
        Null
    })),
];

#[derive(Debug, Clone, Serialize)]
pub struct FunctionInfo {
    pub name: &'static str,
    pub signature: &'static str,
    pub group: Group,
    pub help: &'static str,
}

/// Functions with their names in the given language, for the autocompletion.
pub fn catalog(lang: Lang) -> Vec<FunctionInfo> {
    let i = usize::from(lang == Lang::En);
    FUNCTIONS.iter().map(|f| FunctionInfo { name: f.names[i], signature: if i == 0 { f.signature.0 } else { f.signature.1 }, group: f.group, help: f.help }).collect()
}

/// Lower case without accents, dots or underscores.
fn normal(name: &str) -> String {
    name.to_lowercase()
        .chars()
        .filter(|c| !matches!(c, '.' | '_'))
        .map(|c| match c {
            '\u{e1}' => 'a',
            '\u{e9}' => 'e',
            '\u{ed}' => 'i',
            '\u{f3}' => 'o',
            '\u{fa}' => 'u',
            '\u{f1}' => 'n',
            c => c,
        })
        .collect()
}

// ------------------------------------------------------------------ parser

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Num(f64),
    Str(String),
    /// Name of a column or of a function; quoted names are always columns.
    Name(String, bool),
    Op(&'static str),
}

#[derive(Debug, Clone)]
struct Lexeme {
    token: Token,
    /// First character, counted from zero, and the one after the last.
    span: (usize, usize),
}

fn err(message: impl Into<String>, position: usize) -> StatError {
    StatError::Expression { message: message.into(), position }
}

fn tokenize(source: &str) -> Result<Vec<Lexeme>> {
    let c: Vec<char> = source.chars().collect();
    let mut out: Vec<Lexeme> = Vec::new();
    // A semicolon separates arguments, so then the comma is a decimal mark.
    let semicolons = {
        let mut quote = None;
        c.iter().any(|x| match quote {
            Some(q) => {
                if *x == q {
                    quote = None;
                }
                false
            }
            None => {
                if matches!(x, '"' | '\'' | '`') {
                    quote = Some(*x);
                }
                *x == ';'
            }
        })
    };
    let digit = |i: usize| c.get(i).is_some_and(char::is_ascii_digit);
    let mut depth = 0usize;
    let mut i = 0;
    while i < c.len() {
        let start = i;
        let x = c[i];
        if x.is_whitespace() {
            i += 1;
            continue;
        }
        let token = if x.is_ascii_digit() || (x == '.' && digit(i + 1)) {
            let mut text = String::new();
            let mut mark = false;
            while i < c.len() {
                if digit(i) {
                    text.push(c[i]);
                } else if !mark && (c[i] == '.' || (c[i] == ',' && digit(i + 1) && (semicolons || depth == 0))) {
                    mark = true;
                    text.push('.');
                } else {
                    break;
                }
                i += 1;
            }
            if matches!(c.get(i), Some('e' | 'E')) && (digit(i + 1) || (matches!(c.get(i + 1), Some('+' | '-')) && digit(i + 2))) {
                text.push('e');
                i += 1;
                while i < c.len() && (digit(i) || (matches!(c[i], '+' | '-') && matches!(c[i - 1], 'e' | 'E'))) {
                    text.push(c[i]);
                    i += 1;
                }
            }
            Token::Num(text.parse().map_err(|_| err(tf!("número «{}» no válido", text), start + 1))?)
        } else if x.is_alphabetic() || x == '_' {
            while i < c.len() && (c[i].is_alphanumeric() || c[i] == '_' || (c[i] == '.' && c.get(i + 1).is_some_and(|n| n.is_alphanumeric()))) {
                i += 1;
            }
            Token::Name(c[start..i].iter().collect(), false)
        } else if matches!(x, '"' | '\'' | '`' | '[' | '\u{ab}' | '\u{201c}') {
            let close = match x {
                '[' => ']',
                '\u{ab}' => '\u{bb}',
                '\u{201c}' => '\u{201d}',
                q => q,
            };
            i += 1;
            let mut text = String::new();
            loop {
                match c.get(i) {
                    // A repeated quote stands for the character itself.
                    Some(q) if *q == close && x == close && c.get(i + 1) == Some(&close) => {
                        text.push(close);
                        i += 2;
                    }
                    Some(q) if *q == close => break,
                    Some(q) => {
                        text.push(*q);
                        i += 1;
                    }
                    None => return Err(err(t!("falta cerrar las comillas"), start + 1)),
                }
            }
            i += 1;
            if matches!(x, '`' | '[') { Token::Name(text, true) } else { Token::Str(text) }
        } else {
            let pair: String = c[i..(i + 2).min(c.len())].iter().collect();
            let two = match pair.as_str() {
                "<=" | "=<" => Some("<="),
                ">=" | "=>" => Some(">="),
                "==" => Some("="),
                "<>" | "!=" => Some("<>"),
                "**" => Some("^"),
                "&&" => Some("&"),
                "||" => Some("|"),
                _ => None,
            };
            let one = match x {
                '+' => "+",
                '-' | '\u{2212}' => "-",
                '*' | '×' => "*",
                '/' | '÷' => "/",
                '^' => "^",
                '(' => "(",
                ')' => ")",
                ',' | ';' => ",",
                '<' => "<",
                '>' => ">",
                '=' => "=",
                '\u{2264}' => "<=",
                '\u{2265}' => ">=",
                '\u{2260}' => "<>",
                '&' => "&",
                '|' => "|",
                '!' | '~' => "!",
                _ if two.is_none() => return Err(err(tf!("símbolo «{}» no reconocido", x), start + 1)),
                _ => "",
            };
            i += if two.is_some() { 2 } else { 1 };
            let op = two.unwrap_or(one);
            match op {
                "(" => depth += 1,
                ")" => depth = depth.saturating_sub(1),
                _ => {}
            }
            Token::Op(op)
        };
        out.push(Lexeme { token, span: (start, i) });
    }
    Ok(out)
}

#[derive(Clone)]
enum Node {
    Const(Value),
    Column(usize),
    Position,
    Neg(Box<Node>),
    Not(Box<Node>),
    Bin(&'static str, Box<Node>, Box<Node>),
    Call(Row, Vec<Node>),
    Whole(Whole, Vec<Node>),
    Total(Total, Vec<Node>),
    /// Column computed beforehand.
    Ready(Arc<Vec<Value>>),
}

struct Parser<'a> {
    lexemes: Vec<Lexeme>,
    pos: usize,
    end: usize,
    depth: usize,
    names: &'a [String],
    used: Vec<String>,
}

impl Parser<'_> {
    fn peek(&self) -> Option<&Token> {
        self.lexemes.get(self.pos).map(|l| &l.token)
    }

    fn here(&self) -> usize {
        self.lexemes.get(self.pos).map_or(self.end, |l| l.span.0) + 1
    }

    fn eat(&mut self, op: &str) -> bool {
        let found = matches!(self.peek(), Some(Token::Op(o)) if *o == op);
        self.pos += usize::from(found);
        found
    }

    /// `and` and `or` written between two conditions.
    fn word(&mut self, words: [&str; 2]) -> bool {
        let found = matches!(self.peek(), Some(Token::Name(n, false)) if words.contains(&n.to_lowercase().as_str()));
        self.pos += usize::from(found);
        found
    }

    fn any(&mut self) -> Result<Node> {
        self.depth += 1;
        if self.depth > 100 {
            return Err(err(t!("demasiados niveles de anidamiento"), self.here()));
        }
        let mut left = self.all()?;
        while self.eat("|") || self.word(["o", "or"]) {
            left = Node::Bin("|", left.into(), self.all()?.into());
        }
        self.depth -= 1;
        Ok(left)
    }

    fn all(&mut self) -> Result<Node> {
        let mut left = self.negation()?;
        while self.eat("&") || self.word(["y", "and"]) {
            left = Node::Bin("&", left.into(), self.negation()?.into());
        }
        Ok(left)
    }

    fn negation(&mut self) -> Result<Node> {
        let word = matches!(self.peek(), Some(Token::Name(n, false)) if ["no", "not"].contains(&n.to_lowercase().as_str()))
            && !matches!(self.lexemes.get(self.pos + 1).map(|l| &l.token), None | Some(Token::Op("(")) | Some(Token::Op(_)));
        self.pos += usize::from(word);
        if word || self.eat("!") {
            return Ok(Node::Not(self.negation()?.into()));
        }
        self.comparison()
    }

    fn comparison(&mut self) -> Result<Node> {
        let mut left = self.sum()?;
        while let Some(op) = ["<=", ">=", "<>", "<", ">", "="].into_iter().find(|o| self.eat(o)) {
            left = Node::Bin(op, left.into(), self.sum()?.into());
        }
        Ok(left)
    }

    fn sum(&mut self) -> Result<Node> {
        let mut left = self.product()?;
        while let Some(op) = ["+", "-"].into_iter().find(|o| self.eat(o)) {
            left = Node::Bin(op, left.into(), self.product()?.into());
        }
        Ok(left)
    }

    fn product(&mut self) -> Result<Node> {
        let mut left = self.unary()?;
        while let Some(op) = ["*", "/"].into_iter().find(|o| self.eat(o)) {
            left = Node::Bin(op, left.into(), self.unary()?.into());
        }
        Ok(left)
    }

    fn unary(&mut self) -> Result<Node> {
        if self.eat("-") {
            return Ok(Node::Neg(self.unary()?.into()));
        }
        if self.eat("+") {
            return self.unary();
        }
        let base = self.primary()?;
        if self.eat("^") {
            return Ok(Node::Bin("^", base.into(), self.unary()?.into()));
        }
        Ok(base)
    }

    fn primary(&mut self) -> Result<Node> {
        let at = self.here();
        let Some(token) = self.peek().cloned() else {
            return Err(err(t!("la fórmula está incompleta"), at));
        };
        self.pos += 1;
        match token {
            Token::Num(v) => Ok(Node::Const(Num(v))),
            Token::Str(s) => Ok(Node::Const(Value::text(s))),
            Token::Op("(") => {
                let inner = self.any()?;
                if !self.eat(")") {
                    return Err(err(t!("falta cerrar un paréntesis"), self.here()));
                }
                Ok(inner)
            }
            Token::Name(name, quoted) => {
                if !quoted && matches!(self.peek(), Some(Token::Op("("))) {
                    return self.call(&name, at);
                }
                self.column(&name, quoted, at)
            }
            Token::Op(o) => Err(err(tf!("no se esperaba «{}»", o), at)),
        }
    }

    fn call(&mut self, name: &str, at: usize) -> Result<Node> {
        let key = normal(name);
        let f = FUNCTIONS.iter().find(|f| f.names.contains(&key.as_str())).ok_or_else(|| {
            let near = closest(&key, FUNCTIONS.iter().flat_map(|f| f.names.iter().copied()));
            err(near.map_or_else(|| tf!("no existe la función «{}»", name), |n| tf!("no existe la función «{}»; ¿querías decir «{}»?", name, n)), at)
        })?;
        self.eat("(");
        let mut args = Vec::new();
        if !self.eat(")") {
            loop {
                args.push(self.any()?);
                if self.eat(")") {
                    break;
                }
                if !self.eat(",") {
                    return Err(err(t!("falta cerrar un paréntesis"), self.here()));
                }
            }
        }
        let (lo, hi) = f.args;
        if args.len() < lo || args.len() > hi {
            return Err(err(tf!("la función «{}» se usa así: {}", name, f.signature.usize_pick(name, f.names)), at));
        }
        Ok(match f.body {
            Body::Row(g) => Node::Call(g, args),
            Body::Whole(g) => Node::Whole(g, args),
            Body::Total(g) => Node::Total(g, args),
            Body::Position => Node::Position,
        })
    }

    fn column(&mut self, name: &str, quoted: bool, at: usize) -> Result<Node> {
        let found = self.names.iter().find(|n| *n == name).or_else(|| {
            let lower = name.to_lowercase();
            self.names.iter().find(|n| n.to_lowercase() == lower)
        });
        let Some(found) = found else {
            let key = normal(name);
            if !quoted {
                match key.as_str() {
                    "verdadero" | "true" => return Ok(Node::Const(Bool(true))),
                    "falso" | "false" => return Ok(Node::Const(Bool(false))),
                    "pi" => return Ok(Node::Const(Num(std::f64::consts::PI))),
                    _ => {}
                }
            }
            let near = closest(&key, self.names.iter().map(String::as_str));
            return Err(err(near.map_or_else(|| tf!("no existe la columna «{}»", name), |n| tf!("no existe la columna «{}»; ¿querías decir «{}»?", name, n)), at));
        };
        let i = self.used.iter().position(|u| u == found).unwrap_or_else(|| {
            self.used.push(found.clone());
            self.used.len() - 1
        });
        Ok(Node::Column(i))
    }
}

trait Pick {
    fn usize_pick(&self, name: &str, names: &[&str]) -> &'static str;
}
impl Pick for (&'static str, &'static str) {
    /// Signature in the language in which the name was written.
    fn usize_pick(&self, name: &str, names: &[&str]) -> &'static str {
        if names.get(1).is_some_and(|n| *n == normal(name)) && names[0] != names[1] { self.1 } else { self.0 }
    }
}

/// Name at one or two typing mistakes from the one given.
fn closest<'a>(name: &str, all: impl Iterator<Item = &'a str>) -> Option<&'a str> {
    let limit = if name.chars().count() < 5 { 1 } else { 2 };
    all.map(|n| (distance(name, &normal(n)), n)).filter(|(d, _)| *d <= limit).min_by_key(|(d, _)| *d).map(|x| x.1)
}

fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.chars().enumerate() {
        let mut last = i;
        row[0] = i + 1;
        for (j, y) in b.iter().enumerate() {
            let next = (last + usize::from(x != *y)).min(row[j] + 1).min(row[j + 1] + 1);
            last = row[j + 1];
            row[j + 1] = next;
        }
    }
    row[b.len()]
}

// -------------------------------------------------------------- evaluation

pub struct Formula {
    root: Node,
    columns: Vec<String>,
}

impl Formula {
    /// `names` are the columns that can be used.
    pub fn parse(source: &str, names: &[String]) -> Result<Self> {
        let source = source.trim_start_matches([' ', '=']);
        if source.chars().count() > 10_000 {
            return Err(err(t!("la expresión es demasiado larga"), 10_000));
        }
        let mut p = Parser { lexemes: tokenize(source)?, pos: 0, end: source.chars().count(), depth: 0, names, used: Vec::new() };
        let root = p.any()?;
        if p.pos < p.lexemes.len() {
            return Err(err(t!("sobra texto al final"), p.here()));
        }
        Ok(Self { root, columns: p.used })
    }

    /// Columns that take part, in order of appearance.
    pub fn columns(&self) -> &[String] {
        &self.columns
    }

    /// One value per row.
    pub fn values(&self, df: &DataFrame) -> Result<Vec<Value>> {
        let data: Vec<Vec<Value>> = self.columns.iter().map(|c| read(get(df, c)?)).collect::<Result<_>>()?;
        self.check(&self.root, &data)?;
        let root = prepare(&self.root, &data, df.height());
        Ok(rows(&root, &data, df.height()))
    }

    /// Texts do not take part in arithmetic unless they are written numbers.
    fn check(&self, node: &Node, data: &[Vec<Value>]) -> Result<()> {
        let text = |n: &Node| matches!(n, Node::Const(Text(_))) || matches!(n, Node::Column(i) if data[*i].iter().any(|v| matches!(v, Text(_))));
        match node {
            Node::Neg(a) | Node::Not(a) => self.check(a, data),
            Node::Bin(op, a, b) => {
                if matches!(*op, "+" | "-" | "*" | "/" | "^") && !(*op == "+" && text(a) && text(b)) {
                    for n in [a, b] {
                        if let Node::Column(i) = n.as_ref() {
                            if data[*i].iter().any(|v| matches!(v, Text(_)) && v.as_num().is_none()) && !(*op == "+" && [a, b].into_iter().any(|x| matches!(x.as_ref(), Node::Const(Text(_)) | Node::Call(..)))) {
                                return Err(StatError::NotNumeric(self.columns[*i].clone()));
                            }
                        }
                    }
                }
                self.check(a, data).and_then(|()| self.check(b, data))
            }
            Node::Call(_, a) | Node::Whole(_, a) | Node::Total(_, a) => a.iter().try_for_each(|x| self.check(x, data)),
            _ => Ok(()),
        }
    }

    /// Rows that meet the condition; those where it cannot be decided are left out.
    pub fn mask(&self, df: &DataFrame) -> Result<Vec<bool>> {
        let v = self.values(df)?;
        if v.iter().any(|x| matches!(x, Text(_) | Date(_))) {
            return Err(StatError::invalid(t!("La selección debe ser una condición, por ejemplo «x > 10».")));
        }
        Ok(v.iter().map(|x| x.as_bool() == Some(true)).collect())
    }

    pub fn column(&self, name: &str, df: &DataFrame) -> Result<Series> {
        write(name, &self.values(df)?)
    }
}

/// Keeps the rows that meet a condition.
pub fn select(df: &DataFrame, condition: &str) -> Result<DataFrame> {
    let names: Vec<String> = df.get_column_names().iter().map(|n| n.to_string()).collect();
    let mask = Formula::parse(condition, &names)?.mask(df)?;
    df.filter(&BooleanChunked::from_slice("m".into(), &mask)).map_err(polars_err)
}

/// The same formula after changing the name of a column.
pub fn rename(source: &str, from: &str, to: &str) -> Result<String> {
    let c: Vec<char> = source.chars().collect();
    let lexemes = tokenize(source.trim_start_matches([' ', '=']))?;
    let shift = c.len() - source.trim_start_matches([' ', '=']).chars().count();
    let mut out = String::new();
    let mut at = 0;
    for (i, l) in lexemes.iter().enumerate() {
        let call = matches!(lexemes.get(i + 1).map(|n| &n.token), Some(Token::Op("(")));
        if matches!(&l.token, Token::Name(n, q) if n == from && (*q || !call)) {
            out.extend(&c[at..l.span.0 + shift]);
            out.push_str(&quoted(to));
            at = l.span.1 + shift;
        }
    }
    out.extend(&c[at..]);
    Ok(out)
}

/// Name of a column as it must be written inside a formula.
pub fn quoted(name: &str) -> String {
    let plain = name.chars().next().is_some_and(|c| c.is_alphabetic() || c == '_') && name.chars().all(|c| c.is_alphanumeric() || c == '_');
    let word = ["y", "o", "no", "and", "or", "not"].contains(&name.to_lowercase().as_str());
    if plain && !word { name.into() } else { format!("`{}`", name.replace('`', "``")) }
}

fn read(s: &Series) -> Result<Vec<Value>> {
    Ok(match kind_of(s.dtype()) {
        ColumnKind::Number | ColumnKind::Integer => to_f64(s)?.into_iter().map(Value::num).collect(),
        ColumnKind::Date => to_epoch_ms(s)?.into_iter().map(|v| v.map_or(Null, Date)).collect(),
        ColumnKind::Boolean => s.bool().map_err(polars_err)?.iter().map(|v| v.map_or(Null, Bool)).collect(),
        ColumnKind::Text => to_strings(s)?.into_iter().map(|v| v.map_or(Null, |s| Text(s.into()))).collect(),
    })
}

/// Series of the type that fits every value.
pub fn write(name: &str, v: &[Value]) -> Result<Series> {
    let is = |f: fn(&Value) -> bool| v.iter().any(|x| *x != Null) && v.iter().all(|x| *x == Null || f(x));
    let name = polars::prelude::PlSmallStr::from(name);
    if is(|x| matches!(x, Bool(_))) {
        return Ok(Series::new(name, v.iter().map(Value::as_bool).collect::<Vec<_>>()));
    }
    if is(|x| matches!(x, Date(_))) {
        let ms: Vec<Option<i64>> = v.iter().map(Value::as_date).collect();
        let s = Series::new(name, &ms).cast(&DataType::Datetime(TimeUnit::Milliseconds, None)).map_err(polars_err)?;
        return if ms.iter().flatten().all(|x| x % DAY == 0) { s.cast(&DataType::Date).map_err(polars_err) } else { Ok(s) };
    }
    if v.iter().any(|x| matches!(x, Text(_) | Date(_))) {
        return Ok(Series::new(name, v.iter().map(|x| x.as_text().map(|s| s.to_string())).collect::<Vec<_>>()));
    }
    Ok(Series::new(name, v.iter().map(Value::as_num).collect::<Vec<_>>()))
}

fn rows(root: &Node, data: &[Vec<Value>], n: usize) -> Vec<Value> {
    if let Node::Ready(v) = root {
        return v.to_vec();
    }
    (0..n).into_par_iter().with_min_len(4_096).map(|r| eval(root, data, r)).collect()
}

/// Computes what depends on whole columns, so that the rest goes row by row.
fn prepare(node: &Node, data: &[Vec<Value>], n: usize) -> Node {
    let go = |x: &Node| prepare(x, data, n);
    match node {
        Node::Neg(a) => Node::Neg(go(a).into()),
        Node::Not(a) => Node::Not(go(a).into()),
        Node::Bin(o, a, b) => Node::Bin(o, go(a).into(), go(b).into()),
        Node::Call(f, a) => Node::Call(*f, a.iter().map(go).collect()),
        Node::Total(f, a) if a.len() == 1 => {
            let v = numbers(&rows(&go(&a[0]), data, n));
            Node::Const(if v.is_empty() { Null } else { Value::num(f(v)) })
        }
        Node::Total(f, a) => Node::Total(*f, a.iter().map(go).collect()),
        Node::Whole(f, a) => {
            let extra: Vec<Value> = a[1..].iter().map(|x| eval(&go(x), data, 0)).collect();
            Node::Ready(Arc::new(f(rows(&go(&a[0]), data, n), &extra)))
        }
        other => other.clone(),
    }
}

fn eval(node: &Node, data: &[Vec<Value>], r: usize) -> Value {
    match node {
        Node::Const(v) => v.clone(),
        Node::Column(i) => data[*i].get(r).cloned().unwrap_or(Null),
        Node::Ready(v) => v.get(r).cloned().unwrap_or(Null),
        Node::Position => Num(r as f64 + 1.0),
        Node::Neg(a) => eval(a, data, r).as_num().map_or(Null, |v| Num(-v)),
        Node::Not(a) => eval(a, data, r).as_bool().map_or(Null, |b| Bool(!b)),
        Node::Bin(op, a, b) => binary(op, eval(a, data, r), || eval(b, data, r)),
        Node::Call(f, a) => f(&a.iter().map(|x| eval(x, data, r)).collect::<Vec<_>>()),
        Node::Total(f, a) => {
            let v: Vec<f64> = a.iter().filter_map(|x| eval(x, data, r).as_num()).collect();
            if v.is_empty() { Null } else { Value::num(f(v)) }
        }
        Node::Whole(..) => Null,
    }
}

fn binary(op: &str, a: Value, b: impl FnOnce() -> Value) -> Value {
    match op {
        "&" => return if a.as_bool() == Some(true) { Bool(b().as_bool() == Some(true)) } else { Bool(false) },
        "|" => return if a.as_bool() == Some(true) { Bool(true) } else { Bool(b().as_bool() == Some(true)) },
        _ => {}
    }
    let b = b();
    if let "<" | "<=" | ">" | ">=" | "=" | "<>" = op {
        return compare(&a, &b).map_or(Null, |o| {
            Bool(match op {
                "<" => o.is_lt(),
                "<=" => o.is_le(),
                ">" => o.is_gt(),
                ">=" => o.is_ge(),
                "=" => o.is_eq(),
                _ => o.is_ne(),
            })
        });
    }
    match (op, &a, &b) {
        // Text is joined and dates move by days.
        ("+", Text(x), y) if *y != Null => return y.as_text().map_or(Null, |y| Value::text(format!("{x}{y}"))),
        ("+", x, Text(y)) if *x != Null => return x.as_text().map_or(Null, |x| Value::text(format!("{x}{y}"))),
        ("+", Date(d), Num(k)) | ("+", Num(k), Date(d)) => return Date(d + (k * DAY as f64) as i64),
        ("-", Date(d), Num(k)) => return Date(d - (k * DAY as f64) as i64),
        ("-", Date(x), Date(y)) => return Num((x - y) as f64 / DAY as f64),
        _ => {}
    }
    match (a.as_num(), b.as_num()) {
        (Some(x), Some(y)) => Value::num(match op {
            "+" => x + y,
            "-" => x - y,
            "*" => x * y,
            "/" => x / y,
            _ => x.powf(y),
        }),
        _ => Null,
    }
}

/// Adds or replaces a calculated column.
pub fn derive(df: &DataFrame, name: &str, expression: &str) -> Result<DataFrame> {
    let names: Vec<String> = df.get_column_names().iter().map(|n| n.to_string()).collect();
    let s = Formula::parse(expression, &names)?.column(name, df)?;
    let mut out = df.clone();
    out.with_column(s.into_column()).map_err(polars_err)?;
    Ok(out)
}

/// Epoch milliseconds of a civil date, checked.
pub(crate) fn civil(y: i64, m: i64, d: i64) -> Option<i64> {
    let ms = epoch_ms(y, m, d);
    // Rejects dates such as 31 February, which would roll over.
    ((1..=12).contains(&m) && iso_date(ms) == format!("{y:04}-{m:02}-{d:02}")).then_some(ms)
}

#[cfg(test)]
mod tests {
    use super::*;
    use polars::prelude::df;

    fn frame() -> DataFrame {
        let f = df![
            "Orden" => [27i64, 28, 54, 60],
            "x" => [Some(1.0), None, Some(4.0), Some(9.0)],
            "tipo moneda" => ["1", "2", "2", "5"],
            "nombre" => [Some(" Ana  B"), Some("Luis"), None, Some("Eva")],
            "f" => ["2024-02-28", "2024-12-31", "2023-01-02", "2024-06-15"],
        ]
        .unwrap();
        derive(&f, "f", "fecha(f)").unwrap()
    }

    fn eval_all(e: &str) -> Vec<Value> {
        let f = frame();
        let names: Vec<String> = f.get_column_names().iter().map(|n| n.to_string()).collect();
        Formula::parse(e, &names).unwrap_or_else(|x| panic!("{e}: {}", local(&x.to_string()))).values(&f).unwrap()
    }
    fn n(e: &str) -> Vec<Option<f64>> {
        eval_all(e).iter().map(Value::as_num).collect()
    }
    fn s(e: &str) -> Vec<String> {
        eval_all(e).iter().map(|v| v.as_text().map_or_else(|| "-".into(), |s| s.to_string())).collect()
    }
    fn failure(e: &str) -> String {
        let f = frame();
        let names: Vec<String> = f.get_column_names().iter().map(|n| n.to_string()).collect();
        local(&Formula::parse(e, &names).err().unwrap_or_else(|| panic!("{e} should fail")).to_string()).into_owned()
    }

    #[test]
    fn selections_accept_the_syntax_of_other_packages() {
        let f = frame();
        assert_eq!(select(&f, "Orden<>27&Orden<>54").unwrap().height(), 2);
        assert_eq!(select(&f, "Orden = 27 | orden = 54").unwrap().height(), 2);
        assert_eq!(select(&f, "Orden=27 o Orden=54").unwrap().height(), 2);
        assert_eq!(select(&f, "x > 2 and not Orden = 60").unwrap().height(), 1);
        assert_eq!(select(&f, "[tipo moneda] = 2").unwrap().height(), 2);
        assert_eq!(select(&f, "`tipo moneda` = \"2\" & x > 0").unwrap().height(), 1);
        assert_eq!(select(&f, "x <> 1").unwrap().height(), 2, "missing values are left out");
        assert!(select(&f, "nombre").is_err());
    }

    #[test]
    fn numbers_and_whole_columns() {
        assert_eq!(n("raiz(x) + 1"), [Some(2.0), None, Some(3.0), Some(4.0)]);
        assert_eq!(n("-x^2"), [Some(-1.0), None, Some(-16.0), Some(-81.0)]);
        assert_eq!(n("2^-1^2")[0], Some(0.5));
        assert_eq!(n("media(x)")[1], Some(14.0 / 3.0));
        assert_eq!(n("x - MEAN(x)")[0], Some(1.0 - 14.0 / 3.0));
        assert_eq!(n("max(x, Orden, 30)"), [Some(30.0), Some(30.0), Some(54.0), Some(60.0)]);
        assert_eq!(n("rango(x)"), [Some(1.0), None, Some(2.0), Some(3.0)]);
        assert_eq!(n("retardo(Orden)"), [None, Some(27.0), Some(28.0), Some(54.0)]);
        assert_eq!(n("acumulado(x)")[3], Some(14.0));
        assert_eq!(n("fila()")[3], Some(4.0));
        assert_eq!(n("1 / 0")[0], None);
        // With a semicolon the comma is a decimal mark.
        assert_eq!(n("redondear(2,345; 1)")[0], Some(2.3));
        assert_eq!(n("0,5 + 1")[0], Some(1.5));
        assert_eq!(n("max(1,2)")[0], Some(2.0));
        let z = n("estandarizar(Orden)");
        assert!(z.iter().flatten().sum::<f64>().abs() < 1e-12);
        assert_eq!(n("boxcox(x; 0,5)")[3], Some(4.0));
    }

    #[test]
    fn text_dates_and_logic() {
        assert_eq!(s("recortar(nombre)")[0], "Ana B");
        assert_eq!(s("mayusculas(nombre) + \"!\"")[1..3], ["LUIS!".to_string(), "-".into()]);
        assert_eq!(s("concat(izquierda(nombre; 2); \"-\"; Orden)")[1], "Lu-28");
        assert_eq!(s("parte(texto(f); \"-\"; 2)")[1], "12");
        assert_eq!(n("a\u{f1}o(f)"), n("year(f)"));
        assert_eq!(n("mes(f)"), [Some(2.0), Some(12.0), Some(1.0), Some(6.0)]);
        assert_eq!(n("weekday(f)")[2], Some(1.0));
        assert_eq!(s("f + 2")[0], "2024-03-01");
        assert_eq!(n("f - fecha(2024; 1; 1)")[0], Some(58.0));
        assert_eq!(s("si(x > 2; \"alto\"; \"bajo\")"), ["bajo", "-", "alto", "alto"]);
        assert_eq!(n("sivacio(x; 0)")[1], Some(0.0));
        assert_eq!(s("segun(`tipo moneda`; 1; \"uno\"; 2; \"dos\"; \"otro\")"), ["uno", "dos", "dos", "otro"]);
        assert_eq!(n("entre(Orden; 28; 54)"), [Some(0.0), Some(1.0), Some(1.0), Some(0.0)]);
        assert_eq!(n("esuno(Orden; 27; 60)"), [Some(1.0), Some(0.0), Some(0.0), Some(1.0)]);
        assert_eq!(n("vacio(nombre)")[2], Some(1.0));
    }

    #[test]
    fn output_takes_the_type_of_the_values() {
        let f = frame();
        let kind = |e: &str| kind_of(get(&derive(&f, "nueva", e).unwrap(), "nueva").unwrap().dtype());
        assert_eq!(kind("x * 2"), ColumnKind::Number);
        assert_eq!(kind("x > 2"), ColumnKind::Boolean);
        assert_eq!(kind("f + 1"), ColumnKind::Date);
        assert_eq!(kind("si(x > 2; \"a\"; 3)"), ColumnKind::Text);
    }

    #[test]
    fn mistakes_are_explained() {
        assert!(failure("ordem + 1").contains("Orden"));
        assert!(failure("raizz(x)").contains("raiz"));
        assert!(failure("si(x > 1; 2)").contains("si(condicion; a; b)"));
        assert!(failure("(x + 1").contains("paréntesis"));
        assert!(failure("x + ").contains("incompleta"));
        assert!(failure("x x").contains("sobra"));
        assert!(failure("\"abc").contains("comillas"));
    }

    #[test]
    fn columns_can_be_renamed_inside_a_formula() {
        assert_eq!(rename("x + max(x, `x`) * media(xx)", "x", "peso neto").unwrap(), "`peso neto` + max(`peso neto`, `peso neto`) * media(xx)");
        assert_eq!(rename("= max(max)", "max", "tope").unwrap(), "= max(tope)");
        assert_eq!(quoted("y"), "`y`");
    }

    #[test]
    fn every_function_is_listed_once_per_language() {
        for lang in [Lang::Es, Lang::En] {
            let mut names: Vec<_> = catalog(lang).iter().map(|f| f.name).collect();
            names.sort_unstable();
            let n = names.len();
            names.dedup();
            assert_eq!(names.len(), n);
        }
        let all: Vec<_> = FUNCTIONS.iter().flat_map(|f| f.names.iter().map(|n| (*n, f.signature.0))).collect();
        for (n, s) in &all {
            assert!(all.iter().filter(|(m, _)| m == n).all(|(_, t)| t == s), "{n} means two things");
        }
    }
}
