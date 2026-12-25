//! Covariates of a survival model: numbers, categories with a level of
//! reference, and their interactions.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use stataxis_core::format::auto;
use stataxis_core::{t, tf, Result, StatError, Table};
use std::collections::BTreeMap;

/// Boltzmann's constant in electronvolts per kelvin.
const BOLTZMANN: f64 = 8.617_333_262e-5;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Change {
    #[default]
    None,
    /// Temperatura en grados Celsius: 1/(k·T) con T absoluta, en 1/eV.
    ArrheniusCelsius,
    ArrheniusKelvin,
    ArrheniusFahrenheit,
    /// Logaritmo neperiano, para el modelo de potencia inversa.
    InversePower,
}

impl Change {
    fn apply(self, x: f64) -> f64 {
        let kelvin = |k: f64| if k > 0.0 { 1.0 / (BOLTZMANN * k) } else { f64::NAN };
        match self {
            Self::None => x,
            Self::ArrheniusCelsius => kelvin(x + 273.15),
            Self::ArrheniusKelvin => kelvin(x),
            Self::ArrheniusFahrenheit => kelvin((x - 32.0) / 1.8 + 273.15),
            Self::InversePower => if x > 0.0 { x.ln() } else { f64::NAN },
        }
    }
    pub fn is_arrhenius(self) -> bool {
        matches!(self, Self::ArrheniusCelsius | Self::ArrheniusKelvin | Self::ArrheniusFahrenheit)
    }
}

/// Value of a covariate in a profile.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Setting {
    Number(f64),
    Level(String),
}

/// Combination of values of the covariates for which the model is evaluated.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Profile {
    #[serde(default)]
    pub name: String,
    /// Valor de cada covariable. Las que faltan toman la media o el nivel de referencia.
    #[serde(default)]
    pub values: BTreeMap<String, Setting>,
}

#[derive(Debug, Clone)]
pub enum Kind {
    Numeric { values: Vec<f64>, change: Change },
    /// The first level is the one of reference.
    Factor { codes: Vec<Option<usize>>, levels: Vec<String> },
}

#[derive(Debug, Clone)]
pub struct Covariate {
    pub name: String,
    pub kind: Kind,
}

/// A covariate at a point: its number or the position of its level.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum At {
    Number(f64),
    Level(usize),
}

#[derive(Debug, Clone)]
pub struct Column {
    pub name: String,
    pub term: usize,
    /// Covariates that are multiplied, with their level when they are categories.
    pub parts: Vec<(usize, Option<usize>)>,
}

#[derive(Debug, Clone)]
pub struct Predictors {
    pub covariates: Vec<Covariate>,
    pub terms: Vec<Vec<usize>>,
    pub columns: Vec<Column>,
}

/// What the parameters of an analysis say about its covariates.
pub struct Spec<'a> {
    pub covariates: &'a [String],
    pub categorical: &'a [String],
    pub references: &'a BTreeMap<String, String>,
    pub interactions: &'a [String],
    pub changes: &'a BTreeMap<String, Change>,
    /// Columns without an effect of their own that may appear in interactions.
    pub absorbed: &'a [String],
}

impl Predictors {
    pub fn new(table: &Table, s: &Spec) -> Result<Self> {
        let mut covariates: Vec<Covariate> = vec![];
        for name in s.covariates.iter().chain(s.absorbed) {
            if covariates.iter().any(|c| c.name == *name) {
                return Err(StatError::invalid(tf!("«{}» aparece dos veces en el modelo.", name)));
            }
            let change = s.changes.get(name).copied().unwrap_or_default();
            let number = if s.categorical.contains(name) || s.absorbed.contains(name) { None } else { table.numeric(name).ok() };
            let kind = if let Some(v) = number {
                if let Some(bad) = v.iter().find(|x| x.is_finite() && !change.apply(**x).is_finite()) {
                    return Err(StatError::invalid(tf!("«{}» contiene el valor {}, que no admite la transformación elegida.", name, auto(*bad))));
                }
                Kind::Numeric { values: v.to_vec(), change }
            } else {
                if change != Change::None {
                    return Err(StatError::NotNumeric(name.clone()));
                }
                let f = table.factor(name)?;
                let first = match s.references.get(name).filter(|r| !r.is_empty()) {
                    Some(r) => f.levels.iter().position(|l| l == r).ok_or_else(|| StatError::invalid(tf!("«{}» no aparece en «{}».", r, name)))?,
                    None => 0,
                };
                // The reference goes first and the others keep their order.
                let rank = |c: usize| if c == first { 0 } else if c < first { c + 1 } else { c };
                let mut levels = f.levels.clone();
                if !levels.is_empty() {
                    let r = levels.remove(first);
                    levels.insert(0, r);
                }
                Kind::Factor { codes: f.codes.iter().map(|c| c.map(rank)).collect(), levels }
            };
            covariates.push(Covariate { name: name.clone(), kind });
        }
        let mut terms: Vec<Vec<usize>> = (0..s.covariates.len()).map(|i| vec![i]).collect();
        for i in s.interactions {
            let parts = i
                .split(':')
                .map(|n| covariates.iter().position(|c| c.name == n.trim()).ok_or_else(|| StatError::invalid(tf!("La interacción «{}» usa una variable que no está en el modelo.", i))))
                .collect::<Result<Vec<usize>>>()?;
            let mut unique = parts.clone();
            unique.sort_unstable();
            unique.dedup();
            if unique.len() < 2 || unique.len() != parts.len() {
                return Err(StatError::invalid(tf!("«{}» no es una interacción: escribe dos variables distintas separadas por dos puntos.", i)));
            }
            if !terms.contains(&unique) {
                terms.push(unique);
            }
        }
        Ok(Self { covariates, terms, columns: vec![] })
    }

    /// Whether every covariate used by the model is known in a row.
    pub fn complete(&self, row: usize) -> bool {
        self.covariates.iter().all(|c| match &c.kind {
            Kind::Numeric { values, .. } => values[row].is_finite(),
            Kind::Factor { codes, .. } => codes[row].is_some(),
        })
    }

    /// Keeps the chosen rows and builds the columns of the model with the
    /// levels that they contain.
    pub fn keep(&mut self, rows: &[usize]) -> Result<()> {
        for c in &mut self.covariates {
            match &mut c.kind {
                Kind::Numeric { values, .. } => *values = rows.iter().map(|r| values[*r]).collect(),
                Kind::Factor { codes, levels } => {
                    *codes = rows.iter().map(|r| codes[*r]).collect();
                    let used: Vec<usize> = (0..levels.len()).filter(|l| codes.contains(&Some(*l))).collect();
                    *codes = codes.iter().map(|c| c.and_then(|c| used.iter().position(|u| *u == c))).collect();
                    *levels = used.iter().map(|u| levels[*u].clone()).collect();
                    if levels.len() < 2 {
                        return Err(StatError::invalid(tf!("«{}» tiene una sola categoría y no puede usarse como predictor.", c.name)));
                    }
                    if levels.len() > 60 {
                        return Err(StatError::invalid(tf!("«{}» tiene {} categorías: son demasiadas para este modelo.", c.name, levels.len())));
                    }
                }
            }
        }
        self.columns.clear();
        for (term, members) in self.terms.iter().enumerate() {
            let mut made: Vec<(String, Vec<(usize, Option<usize>)>)> = vec![(String::new(), vec![])];
            for m in members {
                let c = &self.covariates[*m];
                let options: Vec<(String, Option<usize>)> = match &c.kind {
                    Kind::Numeric { change, .. } if change.is_arrhenius() => vec![(format!("1/kT({})", c.name), None)],
                    Kind::Numeric { change: Change::InversePower, .. } => vec![(format!("ln({})", c.name), None)],
                    Kind::Numeric { .. } => vec![(c.name.clone(), None)],
                    Kind::Factor { levels, .. } => levels.iter().enumerate().skip(1).map(|(k, l)| (format!("{}[{l}]", c.name), Some(k))).collect(),
                };
                made = made.iter().flat_map(|(n, p)| options.iter().map(move |(o, k)| (if n.is_empty() { o.clone() } else { format!("{n}:{o}") }, p.iter().copied().chain([(*m, *k)]).collect()))).collect();
            }
            self.columns.extend(made.into_iter().map(|(name, parts)| Column { name, term, parts }));
            if self.columns.len() > 200 {
                return Err(StatError::invalid(t!("El modelo tendría más de 200 coeficientes; reduce las categorías.")));
            }
        }
        Ok(())
    }

    fn part(&self, (c, level): (usize, Option<usize>), at: At) -> f64 {
        match (&self.covariates[c].kind, at, level) {
            (Kind::Numeric { change, .. }, At::Number(x), _) => change.apply(x),
            (Kind::Factor { .. }, At::Level(l), Some(k)) => f64::from(u8::from(l == k)),
            _ => f64::NAN,
        }
    }

    /// Row of the model matrix at a point given for every covariate.
    pub fn row(&self, point: &[At]) -> Vec<f64> {
        self.columns.iter().map(|c| c.parts.iter().map(|p| self.part(*p, point[p.0])).product()).collect()
    }

    /// Columns of the model matrix.
    pub fn matrix(&self) -> Vec<Vec<f64>> {
        let n = self.covariates.first().map_or(0, |c| match &c.kind {
            Kind::Numeric { values, .. } => values.len(),
            Kind::Factor { codes, .. } => codes.len(),
        });
        self.columns
            .iter()
            .map(|c| {
                (0..n)
                    .map(|i| {
                        c.parts
                            .iter()
                            .map(|p| match &self.covariates[p.0].kind {
                                Kind::Numeric { values, .. } => self.part(*p, At::Number(values[i])),
                                Kind::Factor { codes, .. } => codes[i].map_or(f64::NAN, |c| self.part(*p, At::Level(c))),
                            })
                            .product()
                    })
                    .collect()
            })
            .collect()
    }

    /// Mean of the numbers and reference of the categories.
    pub fn center(&self) -> Vec<At> {
        self.covariates
            .iter()
            .map(|c| match &c.kind {
                Kind::Numeric { values, .. } => At::Number(values.iter().sum::<f64>() / values.len() as f64),
                Kind::Factor { .. } => At::Level(0),
            })
            .collect()
    }

    pub fn point(&self, p: &Profile) -> Result<Vec<At>> {
        if let Some(k) = p.values.keys().find(|k| !self.covariates.iter().any(|c| c.name == **k)) {
            return Err(StatError::invalid(tf!("El perfil «{}» da un valor a «{}», que no está en el modelo.", p.name, k)));
        }
        let mut out = self.center();
        for (c, o) in self.covariates.iter().zip(&mut out) {
            let Some(v) = p.values.get(&c.name) else { continue };
            *o = match (&c.kind, v) {
                (Kind::Numeric { change, .. }, Setting::Number(x)) if change.apply(*x).is_finite() => At::Number(*x),
                (Kind::Numeric { .. }, Setting::Number(x)) => return Err(StatError::invalid(tf!("«{}» contiene el valor {}, que no admite la transformación elegida.", c.name, auto(*x)))),
                (Kind::Numeric { .. }, Setting::Level(_)) => return Err(StatError::invalid(tf!("El perfil «{}» necesita un número para «{}».", p.name, c.name))),
                (Kind::Factor { levels, .. }, v) => {
                    let name = match v {
                        Setting::Level(l) => l.clone(),
                        Setting::Number(x) => x.to_string(),
                    };
                    At::Level(levels.iter().position(|l| *l == name).ok_or_else(|| StatError::invalid(tf!("«{}» no aparece en «{}».", name, c.name)))?)
                }
            };
        }
        Ok(out)
    }

    /// Values of a point in words, for the tables.
    pub fn describe(&self, point: &[At]) -> String {
        self.covariates
            .iter()
            .zip(point)
            .map(|(c, a)| match (&c.kind, a) {
                (Kind::Factor { levels, .. }, At::Level(l)) => format!("{} = {}", c.name, levels[*l]),
                (_, At::Number(x)) => format!("{} = {}", c.name, auto(*x)),
                _ => c.name.clone(),
            })
            .collect::<Vec<_>>()
            .join("; ")
    }

    /// Term written with the names of its covariates.
    pub fn term(&self, k: usize) -> String {
        self.terms[k].iter().map(|c| self.covariates[*c].name.as_str()).collect::<Vec<_>>().join(":")
    }

    /// Whether another term contains all the covariates of this one.
    pub fn contained(&self, k: usize) -> bool {
        self.terms.iter().any(|t| t.len() > self.terms[k].len() && self.terms[k].iter().all(|c| t.contains(c)))
    }

    /// Plain effect of a numeric covariate, without interactions.
    pub fn numeric(&self, k: usize) -> Option<&[f64]> {
        match (&self.terms[k][..], self.contained(k)) {
            ([c], false) => match &self.covariates[*c].kind {
                Kind::Numeric { values, .. } => Some(values),
                Kind::Factor { .. } => None,
            },
            _ => None,
        }
    }

    pub fn is_factor(&self, name: &str) -> bool {
        self.covariates.iter().any(|c| c.name == name && matches!(c.kind, Kind::Factor { .. }))
    }
}
