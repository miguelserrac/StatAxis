//! Tables with a design of experiments and columns of random values.

use super::tables::tail;
use super::{DatasetInfo, Engine};
use serde::{Deserialize, Serialize};
use stataxis_core::project::DatasetEntry;
use stataxis_core::format::{auto, clean, num, pct};
use stataxis_core::rng::{open_uniform, seeded_rng, shuffle};
use stataxis_core::table::{Column, Table};
use stataxis_core::{t, tf, Result, StatError};
use stataxis_models::anova::order_balance;
use stataxis_models::doe::designs::{self, Axial, Candidate, Order};
use stataxis_models::factorial::Data;
use stataxis_stats::dist::t_two_sided;
use stataxis_stats::fit::Distribution;

const MAX_RUNS: usize = 100_000;

#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub struct DesignFactor {
    pub name: String,
    /// Niveles del factor, como texto o números.
    pub levels: Vec<String>,
}

/// Forma de elegir las corridas.
#[derive(Debug, Clone, Default, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Layout {
    /// Todas las combinaciones de los niveles.
    #[default]
    Factorial,
    /// Factorial de dos niveles, completo o fraccionario.
    Fraction {
        /// Vacío para la menor fracción que separa los efectos simples de las interacciones dobles.
        #[serde(default)]
        runs: Option<usize>,
        #[serde(default)]
        centers: usize,
    },
    /// Cribado de muchos factores de dos niveles.
    PlackettBurman {
        #[serde(default)]
        runs: Option<usize>,
        #[serde(default)]
        centers: usize,
    },
    CentralComposite {
        #[serde(default)]
        axial: Axial,
        #[serde(default)]
        centers: usize,
    },
    BoxBehnken {
        #[serde(default)]
        centers: usize,
    },
    /// Cada factor es un componente; su único nivel, si lo tiene, es la cantidad mínima.
    Mixture {
        /// Grado del retículo; vacío para el diseño de centroides.
        #[serde(default)]
        degree: Option<usize>,
        /// Añadir el centro y los puntos intermedios.
        #[serde(default)]
        inner: bool,
        #[serde(default = "whole")]
        total: f64,
    },
    /// Matriz ortogonal.
    Taguchi {
        #[serde(default)]
        runs: Option<usize>,
    },
    /// Las corridas que mejor estiman un modelo entre todas las combinaciones.
    DOptimal {
        #[serde(default)]
        order: Order,
        /// Vacío para cuatro más que coeficientes.
        #[serde(default)]
        runs: Option<usize>,
    },
}

fn whole() -> f64 {
    100.0
}

fn one() -> usize {
    1
}
fn order_name() -> String {
    "orden".into()
}

#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub struct DesignSpec {
    pub factors: Vec<DesignFactor>,
    #[serde(default)]
    pub layout: Layout,
    /// Veces que se repite el diseño completo.
    #[serde(default = "one")]
    pub replicates: usize,
    /// Número de órdenes de ejecución al azar.
    #[serde(default = "one")]
    pub orders: usize,
    #[serde(default)]
    pub seed: u64,
    /// Columna vacía para anotar la respuesta; varias, separadas por punto y coma.
    #[serde(default)]
    pub response: Option<String>,
    /// Orden (desde 1) por el que se ordena la tabla.
    #[serde(default)]
    pub sort_by: Option<usize>,
    /// Comienzo del nombre de las columnas de orden.
    #[serde(default = "order_name")]
    pub order_name: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct DesignPreview {
    pub runs: usize,
    pub factors: Vec<String>,
    pub orders: Vec<String>,
    /// p-value of every factor in each order; empty when it cannot be computed.
    pub p_values: Vec<Vec<f64>>,
    /// Position of the order whose smallest p-value is the largest.
    pub best: Option<usize>,
    /// Properties of the design: resolution, aliases, efficiency…
    pub notes: Vec<(String, String)>,
    /// Numbers of runs to choose from.
    pub options: Vec<usize>,
}

/// Values of one factor in every run.
enum Values {
    Number(Vec<f64>),
    Text(Vec<String>),
}

/// Runs without replicates and what is worth saying about them.
struct Plan {
    values: Vec<Values>,
    notes: Vec<(String, String)>,
}

fn number(s: &str) -> Option<f64> {
    let s = s.trim();
    let plain = if s.contains('.') { s.to_string() } else { s.replacen(',', ".", 1) };
    plain.parse().ok().filter(|v: &f64| v.is_finite())
}

impl DesignSpec {
    fn order_columns(&self) -> Vec<String> {
        (1..=self.orders).map(|k| format!("{}_{k}", self.order_name.trim())).collect()
    }

    fn responses(&self) -> Vec<String> {
        self.response.iter().flat_map(|r| r.split(';')).map(|r| r.trim().to_string()).filter(|r| !r.is_empty()).collect()
    }

    /// Different levels of every factor.
    fn levels(&self) -> Result<Vec<Vec<&str>>> {
        self.factors
            .iter()
            .map(|f| {
                let l: Vec<&str> = f.levels.iter().map(|l| l.trim()).filter(|l| !l.is_empty()).collect();
                if l.len() < 2 || (1..l.len()).any(|i| l[..i].contains(&l[i])) {
                    return Err(StatError::invalid(tf!("El factor «{}» necesita al menos dos niveles distintos.", f.name)));
                }
                Ok(l)
            })
            .collect()
    }

    /// Two levels for every factor.
    fn pairs(&self) -> Result<Vec<Vec<&str>>> {
        let l = self.levels()?;
        match self.factors.iter().zip(&l).find(|(_, l)| l.len() != 2) {
            Some((f, _)) => Err(StatError::invalid(tf!("Este diseño usa dos niveles, bajo y alto: «{}» tiene otros.", f.name))),
            None => Ok(l),
        }
    }

    /// Values of coded runs, where -1 and 1 are the two levels.
    fn decode(&self, runs: &[Vec<f64>]) -> Result<Vec<Values>> {
        let levels = self.pairs()?;
        let corners = runs.iter().flatten().all(|v| v.abs() == 1.0);
        self.factors
            .iter()
            .zip(&levels)
            .enumerate()
            .map(|(j, (f, l))| match (number(l[0]), number(l[1])) {
                (Some(a), Some(b)) => {
                    let (lo, hi) = (a.min(b), a.max(b));
                    Ok(Values::Number(runs.iter().map(|r| clean((lo + hi) / 2.0 + r[j] * (hi - lo) / 2.0)).collect()))
                }
                _ if corners => Ok(Values::Text(runs.iter().map(|r| l[usize::from(r[j] > 0.0)].to_string()).collect())),
                _ => Err(StatError::invalid(tf!("Los puntos centrales y axiales necesitan factores numéricos: «{}» no lo es.", f.name))),
            })
            .collect()
    }

    /// Values from the position of the level of every factor.
    fn pick(levels: &[Vec<&str>], runs: usize, at: &dyn Fn(usize, usize) -> usize) -> Vec<Values> {
        levels
            .iter()
            .enumerate()
            .map(|(j, l)| match l.iter().map(|v| number(v)).collect::<Option<Vec<f64>>>() {
                Some(v) => Values::Number((0..runs).map(|i| v[at(i, j)]).collect()),
                None => Values::Text((0..runs).map(|i| l[at(i, j)].to_string()).collect()),
            })
            .collect()
    }

    fn options(&self) -> Vec<usize> {
        let k = self.factors.len();
        match self.layout {
            Layout::Fraction { .. } => designs::fractions(k),
            Layout::PlackettBurman { .. } => [8, 12, 16, 20, 24].into_iter().filter(|n| *n > k).collect(),
            Layout::Taguchi { .. } => {
                let l: Vec<usize> = self.factors.iter().map(|f| f.levels.len()).collect();
                [4, 8, 9, 12, 16, 18, 25, 27, 32].into_iter().filter(|n| designs::taguchi(&l, Some(*n)).is_ok()).collect()
            }
            _ => vec![],
        }
    }

    fn plan(&self) -> Result<Plan> {
        let k = self.factors.len();
        let say = |a: &str, b: String| (a.to_string(), b);
        let center = |mut runs: Vec<Vec<f64>>, n: usize| { runs.extend(std::iter::repeat_n(vec![0.0; k], n)); runs };
        let few = |n: usize| if n > 50 { Err(StatError::invalid(t!("Usa como mucho 50 puntos centrales."))) } else { Ok(()) };
        // The names of the factors as they appear in the aliases.
        let key = || say(t!("Letras"), self.factors.iter().enumerate().map(|(i, f)| format!("{} = {}", designs::letter(i), f.name.trim())).collect::<Vec<_>>().join(", "));
        match &self.layout {
            Layout::Factorial => {
                let levels = self.levels()?;
                let cells = levels.iter().try_fold(1usize, |a, l| a.checked_mul(l.len())).filter(|c| *c <= MAX_RUNS).ok_or_else(|| StatError::invalid(t!("El diseño debe tener entre 1 y 100.000 corridas.")))?;
                // The first factor changes last.
                let every: Vec<usize> = (0..k).map(|j| levels[j + 1..].iter().map(Vec::len).product()).collect();
                Ok(Plan { values: Self::pick(&levels, cells, &|i, j| i / every[j] % levels[j].len()), notes: vec![] })
            }
            Layout::Fraction { runs, centers } => {
                few(*centers)?;
                self.pairs()?;
                let options = designs::fractions(k);
                let clear = || options.iter().copied().find(|n| designs::fraction(k, *n).is_ok_and(|f| f.resolution == 0 || f.resolution >= 4)).or(options.last().copied());
                let n = runs.or_else(clear).ok_or_else(|| StatError::invalid(t!("Un diseño de dos niveles necesita entre 2 y 15 factores.")))?;
                let f = designs::fraction(k, n)?;
                let mut notes = vec![];
                if f.words.is_empty() {
                    notes.push(say(t!("Resolución"), t!("Completa: todos los efectos se estiman por separado").into()));
                } else {
                    let meaning = match f.resolution {
                        3 => t!("los efectos simples se confunden con interacciones dobles"),
                        4 => t!("los efectos simples quedan limpios; las interacciones dobles se confunden entre sí"),
                        _ => t!("los efectos simples y las interacciones dobles quedan limpios"),
                    };
                    let shown = |v: Vec<String>, most: usize, by: &str| { let n = v.len(); let s = v.into_iter().take(most).collect::<Vec<_>>().join(by); if n > most { format!("{s}…") } else { s } };
                    notes.push(say(t!("Resolución"), format!("{}: {meaning}", designs::ROMAN[f.resolution.min(12)])));
                    notes.push(key());
                    notes.push(say(t!("Generadores"), f.generators.join(", ")));
                    notes.push(say(t!("Relación de definición"), format!("I = {}", shown(f.words.iter().map(|w| designs::word(*w)).collect(), 15, " = "))));
                    let a = designs::aliases(k, &f.words);
                    if !a.is_empty() {
                        notes.push(say(t!("Alias"), shown(a, 24, "; ")));
                    }
                }
                Ok(Plan { values: self.decode(&center(f.runs, *centers))?, notes })
            }
            Layout::PlackettBurman { runs, centers } => {
                few(*centers)?;
                self.pairs()?;
                let r = designs::plackett_burman(k, *runs)?;
                let notes = vec![say(t!("Resolución"), t!("III: sirve para descubrir los factores importantes; las interacciones dobles se reparten entre los efectos simples").into())];
                Ok(Plan { values: self.decode(&center(r, *centers))?, notes })
            }
            Layout::CentralComposite { axial, centers } => {
                few(*centers)?;
                let (r, a) = designs::central_composite(k, *axial, *centers)?;
                Ok(Plan { values: self.decode(&r)?, notes: vec![say(t!("Distancia de los puntos axiales"), tf!("{} (en unidades codificadas)", num(if *axial == Axial::Inscribed { 1.0 } else { a }, 4)))] })
            }
            Layout::BoxBehnken { centers } => {
                few(*centers)?;
                Ok(Plan { values: self.decode(&designs::box_behnken(k, *centers)?)?, notes: vec![say(t!("Niveles"), t!("Tres por factor, sin combinar nunca todos los extremos a la vez").into())] })
            }
            Layout::Mixture { degree, inner, total } => {
                let low = self.factors.iter().map(|f| match f.levels.iter().find(|l| !l.trim().is_empty()) {
                    None => Ok(0.0),
                    Some(l) => number(l).filter(|v| *v >= 0.0).ok_or_else(|| StatError::invalid(tf!("La cantidad mínima de «{}» no es un número positivo.", f.name))),
                }).collect::<Result<Vec<f64>>>()?;
                let free = total - low.iter().sum::<f64>();
                if !(free > 0.0 && total.is_finite()) {
                    return Err(StatError::invalid(t!("Las cantidades mínimas suman más que el total de la mezcla.")));
                }
                let runs = designs::simplex(k, *degree, *inner)?;
                let values = (0..k).map(|j| Values::Number(runs.iter().map(|r| clean(low[j] + free * r[j])).collect())).collect();
                Ok(Plan { values, notes: vec![say(t!("Total de cada mezcla"), auto(*total))] })
            }
            Layout::Taguchi { runs } => {
                let levels = self.levels()?;
                let (name, rows) = designs::taguchi(&levels.iter().map(Vec::len).collect::<Vec<_>>(), *runs)?;
                Ok(Plan { values: Self::pick(&levels, rows.len(), &|i, j| rows[i][j]), notes: vec![say(t!("Matriz ortogonal"), name)] })
            }
            Layout::DOptimal { order, runs } => {
                let levels = self.levels()?;
                let candidates: Vec<Candidate> = levels
                    .iter()
                    .map(|l| match l.iter().map(|v| number(v)).collect::<Option<Vec<f64>>>() {
                        Some(v) => {
                            let (lo, hi) = v.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), x| (a.min(*x), b.max(*x)));
                            Candidate::Number(v.iter().map(|x| (2.0 * x - lo - hi) / (hi - lo)).collect())
                        }
                        None => Candidate::Category(l.len()),
                    })
                    .collect();
                let p = designs::coefficients(&candidates, *order);
                let (rows, efficiency) = designs::d_optimal(&candidates, *order, runs.unwrap_or(p + 4), self.seed)?;
                let mut notes = vec![say(t!("Coeficientes del modelo"), p.to_string()), say(t!("Eficiencia D"), pct(efficiency, 1))];
                let short: Vec<&str> = self.factors.iter().zip(&candidates).filter(|(_, c)| matches!(c, Candidate::Number(v) if v.len() < 3)).map(|(f, _)| f.name.trim()).collect();
                if *order == Order::Quadratic && !short.is_empty() {
                    notes.push(say(t!("Sin término cuadrático"), tf!("{}: hace falta un tercer nivel", short.join(", "))));
                }
                Ok(Plan { values: Self::pick(&levels, rows.len(), &|i, j| rows[i][j]), notes })
            }
        }
    }

    /// Factors and orders, one row per run.
    fn table(&self) -> Result<(Table, Vec<(String, String)>)> {
        if self.factors.is_empty() || self.factors.len() > if matches!(self.layout, Layout::Factorial) { 12 } else { 31 } {
            return Err(StatError::invalid(if matches!(self.layout, Layout::Factorial) { t!("Un diseño necesita entre 1 y 12 factores.") } else { t!("Un diseño necesita entre 1 y 31 factores.") }));
        }
        if !(1..=20).contains(&self.orders) {
            return Err(StatError::invalid(t!("El número de órdenes aleatorios debe estar entre 1 y 20.")));
        }
        let mut names: Vec<String> = self.factors.iter().map(|f| f.name.trim().to_string()).collect();
        names.extend(self.order_columns());
        names.extend(self.responses());
        if names.iter().any(|n| n.is_empty() || n.starts_with('_')) {
            return Err(StatError::invalid(t!("Todos los factores necesitan un nombre.")));
        }
        for (i, n) in names.iter().enumerate() {
            if names[..i].contains(n) {
                return Err(StatError::invalid(tf!("El nombre «{}» está repetido.", n)));
            }
        }
        let plan = self.plan()?;
        let once = plan.values.first().map_or(0, |v| match v {
            Values::Number(v) => v.len(),
            Values::Text(v) => v.len(),
        });
        let runs = once.checked_mul(self.replicates).filter(|r| (1..=MAX_RUNS).contains(r)).ok_or_else(|| StatError::invalid(t!("El diseño debe tener entre 1 y 100.000 corridas.")))?;
        let mut columns: Vec<Column> = plan
            .values
            .iter()
            .zip(&names)
            .map(|(v, n)| match v {
                Values::Number(v) => Column::numeric(n.clone(), v.repeat(self.replicates)),
                Values::Text(v) => Column::text(n.clone(), &(0..runs).map(|i| Some(v[i % once].as_str())).collect::<Vec<_>>()),
            })
            .collect();
        for (k, name) in self.order_columns().into_iter().enumerate() {
            let mut order: Vec<f64> = (1..=runs).map(|v| v as f64).collect();
            shuffle(&mut order, &mut seeded_rng(self.seed, 1_000 + k as u64));
            columns.push(Column::numeric(name, order));
        }
        Ok((Table::new(columns), plan.notes))
    }
}

/// p-value of the correlation of every numeric factor with an order.
fn trends(table: &Table, order: &str, factors: &[String]) -> Result<Vec<f64>> {
    let o = table.numeric(order)?;
    let n = o.len() as f64;
    let center = |v: &[f64]| { let m = v.iter().sum::<f64>() / n; v.iter().map(|x| x - m).collect::<Vec<f64>>() };
    let dot = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
    let o = center(o);
    factors
        .iter()
        .map(|f| {
            let x = center(table.numeric(f)?);
            let r = dot(&x, &o) / (dot(&x, &x) * dot(&o, &o)).sqrt();
            Ok(if r.abs() < 1.0 { t_two_sided(r * ((n - 2.0) / (1.0 - r * r)).sqrt(), n - 2.0) } else { 0.0 })
        })
        .collect()
}

impl Engine {
    /// Checks the design and the balance of its random orders without creating it.
    pub fn preview_design(&self, spec: &DesignSpec) -> Result<DesignPreview> {
        let (table, notes) = spec.table()?;
        let factors: Vec<String> = spec.factors.iter().map(|f| f.name.trim().to_string()).collect();
        let orders = spec.order_columns();
        // Without replicates of any kind there is no error to compare with.
        let p_values: Vec<Vec<f64>> = orders
            .iter()
            .map(|o| match spec.layout {
                Layout::Factorial | Layout::Fraction { .. } | Layout::PlackettBurman { .. } | Layout::Taguchi { .. } => Data::read(&table, o, &factors).and_then(|d| order_balance(&d)),
                _ => trends(&table, o, &factors),
            })
            .collect::<Result<_>>().unwrap_or_default();
        let least = |v: &Vec<f64>| v.iter().copied().fold(f64::INFINITY, f64::min);
        let best = (0..p_values.len()).max_by(|a, b| least(&p_values[*a]).total_cmp(&least(&p_values[*b])));
        Ok(DesignPreview { runs: table.n_rows(), factors, orders, p_values, best, notes, options: spec.options() })
    }

    pub fn create_design(&self, spec: &DesignSpec, name: Option<String>) -> Result<DatasetInfo> {
        let (mut table, _) = spec.table()?;
        if let Some(k) = spec.sort_by {
            let column = k.checked_sub(1).and_then(|k| spec.order_columns().get(k).cloned()).ok_or_else(|| StatError::invalid(t!("Ese orden no existe en el diseño.")))?;
            let order = table.numeric(&column)?.to_vec();
            let mut rows: Vec<usize> = (0..order.len()).collect();
            rows.sort_by(|a, b| order[*a].total_cmp(&order[*b]));
            let frame = stataxis_io::reshape::take(&stataxis_io::convert::from_table(&table)?, &rows)?;
            table = stataxis_io::convert::to_table(&frame, &[])?;
        }
        let mut frame = stataxis_io::convert::from_table(&table)?;
        for r in spec.responses() {
            frame = stataxis_io::set_column(&frame, stataxis_io::numeric_series(&r, vec![None; table.n_rows()]))?;
        }
        self.add_table(name.or_else(|| Some(self.say(t!("Diseño de experimento")))), frame, None)
    }

    /// Adds a column with random values of a distribution.
    pub fn random_column(&self, id: &str, name: &str, distribution: &Distribution, seed: u64) -> Result<DatasetInfo> {
        distribution.validate()?;
        let name = name.trim();
        if name.is_empty() {
            return Err(StatError::invalid(t!("Escribe el nombre de la columna.")));
        }
        if self.dataset(id)?.columns.iter().any(|c| c.name == name) {
            return Err(StatError::invalid(tf!("Ya existe una columna llamada «{}».", name)));
        }
        let before = self.snapshot(id)?;
        let split = tail(&before.recipe);
        let base = self.compute(&DatasetEntry { recipe: before.recipe[..split].to_vec(), ..self.entry(id)? })?;
        let mut rng = seeded_rng(seed, 2_000);
        let values = (0..base.height()).map(|_| Some(distribution.quantile(open_uniform(&mut rng)))).collect();
        let base = stataxis_io::set_column(&base, stataxis_io::numeric_series(name, values))?;
        let recipe = before.recipe[split..].to_vec();
        self.replace_table(id, before, base, recipe)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn coins() -> DesignSpec {
        let f = |name: &str, levels: &[&str]| DesignFactor { name: name.into(), levels: levels.iter().map(|l| l.to_string()).collect() };
        DesignSpec {
            factors: vec![f("moneda", &["2 €", "20 c", "2 c"]), f("mano", &["derecha", "izquierda"]), f("angulo", &["0", "45"]), f("alumno", &["al_1", "al_2"]), f("altura", &["20 cm", "brazo_H", "brazo_V"])],
            layout: Layout::Factorial,
            replicates: 1,
            orders: 6,
            seed: 7,
            response: Some("distancia".into()),
            sort_by: Some(2),
            order_name: "orden".into(),
        }
    }

    #[test]
    fn full_factorial_with_random_orders() {
        let e = Engine::new().unwrap();
        let p = e.preview_design(&coins()).unwrap();
        assert_eq!((p.runs, p.orders.len(), p.p_values[0].len()), (72, 6, 5));
        let d = e.create_design(&coins(), None).unwrap();
        assert_eq!((d.rows, d.columns.len()), (72, 12));
        let rows = e.rows(&d.id, 0, 72).unwrap();
        // Sorted by the second order, with each combination once.
        assert!(rows.iter().enumerate().all(|(i, r)| r[6].as_f64() == Some(i as f64 + 1.0) && r[11].is_null()));
        let mut cells: Vec<String> = rows.iter().map(|r| format!("{:?}", &r[..5])).collect();
        cells.sort();
        cells.dedup();
        assert_eq!(cells.len(), 72);
        assert!(rows.iter().all(|r| r[2].is_number() && r[0].is_string()));
        // The same seed gives the same experiment and another one does not.
        let again = e.preview_design(&coins()).unwrap();
        assert_eq!(again.p_values, p.p_values);
        assert_ne!(e.preview_design(&DesignSpec { seed: 8, ..coins() }).unwrap().p_values, p.p_values);
        assert!(e.preview_design(&DesignSpec { replicates: 0, ..coins() }).is_err());
        let mut repeated = coins();
        repeated.factors[1].name = "moneda".into();
        assert!(e.preview_design(&repeated).is_err());
    }

    #[test]
    fn every_kind_of_design() {
        let e = Engine::new().unwrap();
        let f = |name: &str, levels: &[&str]| DesignFactor { name: name.into(), levels: levels.iter().map(|l| l.to_string()).collect() };
        let numbers = |k: usize| (0..k).map(|i| f(&format!("x{i}"), &["10", "20"])).collect::<Vec<_>>();
        let make = |factors: Vec<DesignFactor>, layout: Layout| DesignSpec { factors, layout, replicates: 1, orders: 2, seed: 1, response: Some("y1; y2".into()), sort_by: None, order_name: "orden".into() };
        let runs = |s: &DesignSpec| e.preview_design(s).map(|p| p.runs);
        let p = e.preview_design(&make(numbers(5), Layout::Fraction { runs: None, centers: 3 })).unwrap();
        assert_eq!((p.runs, p.options), (19, vec![8, 16, 32]));
        assert!(p.notes.iter().any(|n| n.1.contains("E = ABCD")));
        let labels = vec![f("a", &["no", "sí"]), f("b", &["1", "2"]), f("c", &["1", "2"])];
        assert_eq!(runs(&make(labels.clone(), Layout::Fraction { runs: Some(4), centers: 0 })).unwrap(), 4);
        assert!(runs(&make(labels, Layout::Fraction { runs: Some(4), centers: 1 })).is_err());
        assert_eq!(runs(&make(numbers(9), Layout::PlackettBurman { runs: None, centers: 0 })).unwrap(), 12);
        assert_eq!(runs(&make(numbers(3), Layout::BoxBehnken { centers: 3 })).unwrap(), 15);
        let ccd = make(numbers(2), Layout::CentralComposite { axial: Axial::Rotatable, centers: 5 });
        assert_eq!(e.preview_design(&ccd).unwrap().p_values[0].len(), 2);
        let d = e.create_design(&ccd, None).unwrap();
        assert_eq!((d.rows, d.columns.len()), (13, 6));
        let x: Vec<f64> = e.rows(&d.id, 0, 13).unwrap().iter().map(|r| r[0].as_f64().unwrap()).collect();
        assert!((x.iter().copied().fold(0.0, f64::max) - 22.071_067_811_9).abs() < 1e-9);
        let mix = make(vec![f("a", &["20"]), f("b", &[]), f("c", &["10"])], Layout::Mixture { degree: Some(2), inner: true, total: 100.0 });
        let d = e.create_design(&mix, None).unwrap();
        for r in e.rows(&d.id, 0, 20).unwrap() {
            let v: Vec<f64> = (0..3).map(|j| r[j].as_f64().unwrap()).collect();
            assert!((v.iter().sum::<f64>() - 100.0).abs() < 1e-9 && v[0] >= 20.0 && v[2] >= 10.0);
        }
        let three = |k: usize| (0..k).map(|i| f(&format!("x{i}"), &["1", "2", "3"])).collect::<Vec<_>>();
        assert_eq!(runs(&make(three(4), Layout::Taguchi { runs: None })).unwrap(), 9);
        let mut mixed = three(2);
        mixed.push(f("tipo", &["A", "B", "C"]));
        let p = e.preview_design(&make(mixed, Layout::DOptimal { order: Order::Quadratic, runs: None })).unwrap();
        // Constant, 4 simple, 5 double and 2 squared terms, and four more runs.
        assert_eq!(p.runs, 16);
    }

    #[test]
    fn random_columns_follow_their_distribution() {
        let e = Engine::new().unwrap();
        let d = e.create_design(&DesignSpec { replicates: 100, ..coins() }, None).unwrap();
        let f = Distribution::F { df1: 3.0, df2: 12.0 };
        let info = e.random_column(&d.id, "f", &f, 3).unwrap();
        assert_eq!(info.columns.last().unwrap().name, "f");
        let v: Vec<f64> = stataxis_io::convert::to_f64(stataxis_io::convert::get(&e.frame(&d.id).unwrap(), "f").unwrap()).unwrap();
        assert_eq!(v.len(), 7_200);
        // Mean df2 / (df2 - 2) and one value in twenty over F(0.95).
        assert!((v.iter().sum::<f64>() / 7_200.0 - 1.2).abs() < 0.06);
        assert!((v.iter().filter(|x| **x > 3.4903).count() as f64 / 7_200.0 - 0.05).abs() < 0.01);
        assert!(e.random_column(&d.id, "f", &f, 3).is_err());
        assert_eq!(e.undo(&d.id).unwrap().columns.len(), 12);
    }
}
