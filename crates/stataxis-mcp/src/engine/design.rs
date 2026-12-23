//! Tables with a design of experiments and columns of random values.

use super::tables::tail;
use super::{DatasetInfo, Engine};
use serde::{Deserialize, Serialize};
use stataxis_core::project::DatasetEntry;
use stataxis_core::rng::{open_uniform, seeded_rng, shuffle};
use stataxis_core::table::{Column, Table};
use stataxis_core::{t, tf, Result, StatError};
use stataxis_models::anova::order_balance;
use stataxis_models::factorial::Data;
use stataxis_stats::fit::Distribution;

const MAX_RUNS: usize = 100_000;

#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub struct DesignFactor {
    pub name: String,
    /// Niveles del factor, como texto o números.
    pub levels: Vec<String>,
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
    /// Veces que se repite el diseño completo.
    #[serde(default = "one")]
    pub replicates: usize,
    /// Número de órdenes de ejecución al azar.
    #[serde(default = "one")]
    pub orders: usize,
    #[serde(default)]
    pub seed: u64,
    /// Columna vacía para anotar la respuesta.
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

    /// Factors, orders and the empty response, one row per run.
    fn table(&self) -> Result<Table> {
        if self.factors.is_empty() || self.factors.len() > 12 {
            return Err(StatError::invalid(t!("Un diseño necesita entre 1 y 12 factores.")));
        }
        if !(1..=20).contains(&self.orders) {
            return Err(StatError::invalid(t!("El número de órdenes aleatorios debe estar entre 1 y 20.")));
        }
        let mut names: Vec<String> = self.factors.iter().map(|f| f.name.trim().to_string()).collect();
        names.extend(self.order_columns());
        names.extend(self.response.iter().map(|r| r.trim().to_string()).filter(|r| !r.is_empty()));
        if names.iter().any(|n| n.is_empty() || n.starts_with('_')) {
            return Err(StatError::invalid(t!("Todos los factores necesitan un nombre.")));
        }
        for (i, n) in names.iter().enumerate() {
            if names[..i].contains(n) {
                return Err(StatError::invalid(tf!("El nombre «{}» está repetido.", n)));
            }
        }
        let levels: Vec<Vec<&str>> = self
            .factors
            .iter()
            .map(|f| {
                let l: Vec<&str> = f.levels.iter().map(|l| l.trim()).filter(|l| !l.is_empty()).collect();
                if l.len() < 2 || (1..l.len()).any(|i| l[..i].contains(&l[i])) {
                    return Err(StatError::invalid(tf!("El factor «{}» necesita al menos dos niveles distintos.", f.name)));
                }
                Ok(l)
            })
            .collect::<Result<_>>()?;
        let cells = levels.iter().try_fold(1usize, |a, l| a.checked_mul(l.len()));
        let runs = cells.and_then(|c| c.checked_mul(self.replicates)).filter(|r| (1..=MAX_RUNS).contains(r));
        let Some(runs) = runs else { return Err(StatError::invalid(t!("El diseño debe tener entre 1 y 100.000 corridas."))) };
        let mut every = runs;
        let mut columns = Vec::new();
        for (k, l) in levels.iter().enumerate() {
            // The first factor changes last, within each replicate.
            every = if k == 0 { runs / self.replicates / l.len() } else { every / l.len() };
            let at = |i: usize| i / every % l.len();
            let numbers: Option<Vec<f64>> = l.iter().map(|v| number(v)).collect();
            columns.push(match numbers {
                Some(v) => Column::numeric(names[k].clone(), (0..runs).map(|i| v[at(i)]).collect()),
                None => Column::text(names[k].clone(), &(0..runs).map(|i| Some(l[at(i)])).collect::<Vec<_>>()),
            });
        }
        for (k, name) in self.order_columns().into_iter().enumerate() {
            let mut order: Vec<f64> = (1..=runs).map(|v| v as f64).collect();
            shuffle(&mut order, &mut seeded_rng(self.seed, 1_000 + k as u64));
            columns.push(Column::numeric(name, order));
        }
        Ok(Table::new(columns))
    }
}

impl Engine {
    /// Checks the design and the balance of its random orders without creating it.
    pub fn preview_design(&self, spec: &DesignSpec) -> Result<DesignPreview> {
        let table = spec.table()?;
        let factors: Vec<String> = spec.factors.iter().map(|f| f.name.trim().to_string()).collect();
        let orders = spec.order_columns();
        // Without replicates of any kind there is no error to compare with.
        let p_values: Vec<Vec<f64>> = orders.iter().map(|o| Data::read(&table, o, &factors).and_then(|d| order_balance(&d))).collect::<Result<_>>().unwrap_or_default();
        let least = |v: &Vec<f64>| v.iter().copied().fold(f64::INFINITY, f64::min);
        let best = (0..p_values.len()).max_by(|a, b| least(&p_values[*a]).total_cmp(&least(&p_values[*b])));
        Ok(DesignPreview { runs: table.n_rows(), factors, orders, p_values, best })
    }

    pub fn create_design(&self, spec: &DesignSpec, name: Option<String>) -> Result<DatasetInfo> {
        let mut table = spec.table()?;
        if let Some(k) = spec.sort_by {
            let column = k.checked_sub(1).and_then(|k| spec.order_columns().get(k).cloned()).ok_or_else(|| StatError::invalid(t!("Ese orden no existe en el diseño.")))?;
            let order = table.numeric(&column)?.to_vec();
            let mut rows: Vec<usize> = (0..order.len()).collect();
            rows.sort_by(|a, b| order[*a].total_cmp(&order[*b]));
            let frame = stataxis_io::reshape::take(&stataxis_io::convert::from_table(&table)?, &rows)?;
            table = stataxis_io::convert::to_table(&frame, &[])?;
        }
        let mut frame = stataxis_io::convert::from_table(&table)?;
        if let Some(r) = spec.response.as_deref().map(str::trim).filter(|r| !r.is_empty()) {
            frame = stataxis_io::set_column(&frame, stataxis_io::numeric_series(r, vec![None; table.n_rows()]))?;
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
