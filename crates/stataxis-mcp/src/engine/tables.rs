//! Tables kept in the project: creation, changes, undo and the check of
//! which results no longer match their data.

use super::{lock, new_id, DatasetInfo, Engine};
use crate::run::mentioned;
use serde_json::Value;
use stataxis_core::i18n::Lang;
use stataxis_core::project::DatasetEntry;
use stataxis_core::table::{Column, ColumnData};
use stataxis_core::{t, tf, DataSource, Result, ResultRecord, StatError, TransformStep};
use stataxis_io::convert::to_column;
use stataxis_io::edit::{self, TableEdit};
use stataxis_io::formula::{self, Formula};
use stataxis_io::reshape::{self, Search};
use stataxis_io::DataFrame;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use stataxis_core::RunContext;

/// Prefix of the columns created without a name.
const PREFIX: &str = "Col_";
const MAX_UNDO: usize = 200;
/// Memory that the earlier versions of one table may keep alive.
const MAX_UNDO_BYTES: usize = 256 << 20;

/// State of a dataset before or after a change.
#[derive(Clone)]
pub(super) struct Snapshot {
    source: DataSource,
    pub(super) recipe: Vec<TransformStep>,
    table: Option<DataFrame>,
}

#[derive(Default)]
pub(super) struct History {
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
}

impl History {
    pub(super) fn counts(&self) -> (usize, usize) {
        (self.undo.len(), self.redo.len())
    }
}

/// First step of the calculated columns that close a recipe.
pub(super) fn tail(recipe: &[TransformStep]) -> usize {
    recipe.iter().rposition(|s| !matches!(s, TransformStep::Derive { .. })).map_or(0, |i| i + 1)
}

/// Columns that are recalculated and cannot be typed.
pub(super) fn calculated(recipe: &[TransformStep]) -> Vec<String> {
    recipe[tail(recipe)..].iter().filter_map(|s| if let TransformStep::Derive { name, .. } = s { Some(name.trim().to_string()) } else { None }).collect()
}

struct Draft {
    base: DataFrame,
    steps: Vec<TransformStep>,
    /// Columns that are seen, calculated ones included.
    width: usize,
}

impl Draft {
    fn is_calculated(&self, name: &str) -> bool {
        self.steps.iter().any(|s| matches!(s, TransformStep::Derive { name: n, .. } if n.trim() == name))
    }

    /// Position in the stored table of a column of the screen. The calculated
    /// ones go after the others.
    fn place(&self, column: usize) -> usize {
        if column >= self.width { column - (self.width - self.base.width()) } else { column }
    }

    fn typed(&self, column: usize, columns: usize) -> Result<usize> {
        let names: Vec<String> = self.base.get_column_names().iter().map(|n| n.to_string()).collect();
        let hit = (column..column + columns).find(|i| *i < self.width && names.get(*i).is_none_or(|n| self.is_calculated(n)));
        match hit {
            Some(_) => Err(StatError::invalid(t!("Las columnas calculadas no se escriben a mano. Cambia su fórmula o conviértela en valores."))),
            None => Ok(self.place(column)),
        }
    }

    fn uses(&self, column: &str) -> Option<String> {
        let names = vec![column.to_string()];
        self.steps.iter().find_map(|s| match s {
            // Parsing with a single known column tells whether it takes part.
            TransformStep::Derive { name, expression } if formula::rename(expression, column, "\u{1}").is_ok_and(|r| r != *expression) || Formula::parse(expression, &names).is_ok_and(|f| !f.columns().is_empty()) => Some(name.clone()),
            _ => None,
        })
    }

    fn apply(&mut self, change: &TableEdit, lang: Lang) -> Result<()> {
        if matches!(change, TableEdit::Sort { .. } | TableEdit::Keep { .. } | TableEdit::Dedupe { .. }) {
            let full = stataxis_io::recipe::apply(&self.base, &self.steps)?;
            if let Some(rows) = edit::rows_after(&full, change)? {
                self.base = reshape::take(&self.base, &rows)?;
            }
            return Ok(());
        }
        let change = match change.clone() {
            TableEdit::Write { row, column, cells, header } => {
                let n = cells.iter().map(Vec::len).max().unwrap_or(0);
                TableEdit::Write { row, column: self.typed(column, n)?, cells, header }
            }
            TableEdit::Fill { row, column, rows, columns, pattern, right } => TableEdit::Fill { row, column: self.typed(column, columns)?, rows, columns, pattern, right },
            TableEdit::RenameColumn { from, to } => {
                let to = to.trim().to_string();
                if to.is_empty() {
                    return Err(StatError::invalid(t!("El nombre no puede estar vacío.")));
                }
                if from != to && (self.is_calculated(&to) || self.base.column(&to).is_ok()) {
                    return Err(StatError::invalid(tf!("Ya existe una columna llamada «{}».", to)));
                }
                for s in &mut self.steps {
                    if let TransformStep::Derive { name, expression } = s {
                        *expression = formula::rename(expression, &from, &to)?;
                        if name.trim() == from {
                            *name = to.clone();
                        }
                    }
                }
                if self.base.column(&from).is_err() {
                    return if self.is_calculated(&to) { Ok(()) } else { Err(StatError::ColumnNotFound(from)) };
                }
                TableEdit::RenameColumn { from, to }
            }
            TableEdit::DeleteColumns { columns } => {
                self.steps.retain(|s| !matches!(s, TransformStep::Derive { name, .. } if columns.iter().any(|c| c == name.trim())));
                for c in &columns {
                    if let Some(user) = self.uses(c) {
                        return Err(StatError::invalid(tf!("La columna «{}» se usa en la fórmula de «{}».", c, user)));
                    }
                }
                let stored: Vec<String> = columns.into_iter().filter(|c| self.base.column(c).is_ok()).collect();
                if stored.is_empty() {
                    return Ok(());
                }
                TableEdit::DeleteColumns { columns: stored }
            }
            TableEdit::AddColumn { name, at, kind } => {
                if let Some(n) = name.as_deref().filter(|n| self.is_calculated(n.trim())) {
                    return Err(StatError::invalid(tf!("Ya existe una columna llamada «{}».", n)));
                }
                TableEdit::AddColumn { name, at: at.map(|a| self.place(a)), kind }
            }
            other => other,
        };
        let before = self.base.width();
        self.base = edit::apply(&self.base, &change, PREFIX, lang)?;
        self.width = self.width + self.base.width() - before;
        Ok(())
    }
}

/// Table made from another one, which does not change.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Reshape {
    /// Pone varias columnas una debajo de otra.
    Stack {
        columns: Vec<String>,
        /// Columnas que se repiten para identificar cada fila.
        #[serde(default)]
        keep: Vec<String>,
        #[serde(default)]
        value: Option<String>,
        #[serde(default)]
        label: Option<String>,
    },
    /// Crea una columna por cada valor de `label`.
    Unstack {
        label: String,
        value: String,
        #[serde(default)]
        keep: Vec<String>,
    },
    /// Copia las filas que cumplen una condición; vacía, todas.
    Copy {
        #[serde(default)]
        condition: String,
    },
}

/// What a formula gives, shown while it is written.
#[derive(Debug, Clone, Serialize)]
pub struct FormulaPreview {
    pub kind: stataxis_io::convert::ColumnKind,
    pub sample: Vec<Value>,
}

impl Engine {
    /// New table to be filled by hand, or with the data given as rows of cells.
    pub fn create_table(&self, name: Option<String>, columns: Option<usize>, cells: Vec<Vec<Value>>, header: bool) -> Result<DatasetInfo> {
        let mut frame = edit::blank(columns.unwrap_or(4).clamp(1, 500), PREFIX)?;
        if !cells.is_empty() {
            let width = cells.iter().map(Vec::len).max().unwrap_or(1).max(1);
            frame = edit::apply(&edit::blank(width, PREFIX)?, &TableEdit::Write { row: 0, column: 0, cells, header }, PREFIX, self.lang())?;
        }
        self.add_table(name, frame, None)
    }

    /// Adds a computed table to the project.
    pub fn add_table(&self, name: Option<String>, frame: DataFrame, from: Option<DataSource>) -> Result<DatasetInfo> {
        let name = name.filter(|n| !n.trim().is_empty()).map_or_else(|| self.next_table_name(), |n| n.trim().to_string());
        let entry = DatasetEntry { id: new_id("ds"), name: self.free_name(name), source: DataSource::Table { from: from.map(Box::new) }, recipe: vec![], data: None };
        lock(&self.0.tables).insert(entry.id.clone(), frame);
        self.add(entry)
    }

    fn next_table_name(&self) -> String {
        let word = self.say(t!("Tabla"));
        let taken = self.datasets();
        (1..).map(|i| format!("{word} {i}")).find(|n| taken.iter().all(|d| d.name != *n)).unwrap_or(word)
    }

    pub(super) fn snapshot(&self, id: &str) -> Result<Snapshot> {
        let entry = self.entry(id)?;
        Ok(Snapshot { source: entry.source, recipe: entry.recipe, table: lock(&self.0.tables).get(id).cloned() })
    }

    /// Changes the cells, rows or columns. The original file is never touched:
    /// the first change turns the data into a table of the project.
    pub fn edit_table(&self, id: &str, changes: &[TableEdit]) -> Result<DatasetInfo> {
        let before = self.snapshot(id)?;
        let split = tail(&before.recipe);
        let base = match (&before.table, split) {
            (Some(t), 0) => t.clone(),
            _ => self.compute(&DatasetEntry { recipe: before.recipe[..split].to_vec(), ..self.entry(id)? })?,
        };
        let steps = before.recipe[split..].to_vec();
        let extra = calculated(&steps).iter().filter(|c| base.column(c).is_err()).count();
        let mut draft = Draft { width: base.width() + extra, base, steps };
        for c in changes {
            if let TableEdit::SetKind { column, .. } = c {
                self.freeze(&mut draft, column)?;
            }
            draft.apply(c, self.lang())?;
        }
        self.replace_table(id, before, draft.base, draft.steps)
    }

    /// Turns a calculated column into plain values.
    pub fn freeze_column(&self, id: &str, column: &str) -> Result<DatasetInfo> {
        let before = self.snapshot(id)?;
        let split = tail(&before.recipe);
        let base = self.compute(&DatasetEntry { recipe: before.recipe[..split].to_vec(), ..self.entry(id)? })?;
        let mut draft = Draft { width: base.width(), base, steps: before.recipe[split..].to_vec() };
        self.freeze(&mut draft, column)?;
        self.replace_table(id, before, draft.base, draft.steps)
    }

    fn freeze(&self, draft: &mut Draft, column: &str) -> Result<()> {
        if !draft.is_calculated(column) {
            return Ok(());
        }
        let full = stataxis_io::recipe::apply(&draft.base, &draft.steps)?;
        let s = stataxis_io::convert::get(&full, column)?.clone();
        draft.base = stataxis_io::set_column(&draft.base, s)?;
        draft.steps.retain(|s| !matches!(s, TransformStep::Derive { name, .. } if name.trim() == column));
        Ok(())
    }

    /// Writes the result of an operation over the whole table.
    pub fn overwrite(&self, id: &str, frame: DataFrame) -> Result<DatasetInfo> {
        let before = self.snapshot(id)?;
        self.replace_table(id, before, frame, vec![])
    }

    pub(super) fn replace_table(&self, id: &str, before: Snapshot, table: DataFrame, recipe: Vec<TransformStep>) -> Result<DatasetInfo> {
        let from = match &before.source {
            DataSource::Table { from } => from.clone(),
            other => Some(Box::new(other.clone())),
        };
        let after = Snapshot { source: DataSource::Table { from }, recipe, table: Some(table) };
        self.restore(id, after)?;
        self.remember(id, before);
        self.dataset(id)
    }

    pub(super) fn remember(&self, id: &str, before: Snapshot) {
        let mut all = lock(&self.0.histories);
        let h = all.entry(id.into()).or_default();
        h.redo.clear();
        h.undo.push(before);
        // Versions share the columns that did not change; counting a whole
        // table for every one of them is a safe upper bound once it is large.
        let bytes = |s: &Snapshot| s.table.as_ref().map_or(0, stataxis_io::estimated_bytes);
        let mut total: usize = h.undo.iter().map(bytes).sum();
        while h.undo.len() > MAX_UNDO || (total > MAX_UNDO_BYTES && h.undo.len() > 5) {
            total -= bytes(&h.undo.remove(0));
        }
    }

    fn restore(&self, id: &str, s: Snapshot) -> Result<DatasetInfo> {
        self.commit(id, |e| (e.source, e.recipe) = (s.source, s.recipe), Some(s.table), true)
    }

    /// Returns to the version before the last change.
    pub fn undo(&self, id: &str) -> Result<DatasetInfo> {
        self.travel(id, true)
    }

    pub fn redo(&self, id: &str) -> Result<DatasetInfo> {
        self.travel(id, false)
    }

    fn travel(&self, id: &str, back: bool) -> Result<DatasetInfo> {
        let now = self.snapshot(id)?;
        let target = lock(&self.0.histories).get(id).and_then(|h| if back { h.undo.last() } else { h.redo.last() }.cloned());
        let Some(target) = target else {
            return Err(StatError::invalid(if back { t!("No hay cambios que deshacer.") } else { t!("No hay cambios que rehacer.") }));
        };
        self.restore(id, target)?;
        if let Some(h) = lock(&self.0.histories).get_mut(id) {
            let (from, to) = if back { (&mut h.undo, &mut h.redo) } else { (&mut h.redo, &mut h.undo) };
            from.pop();
            to.push(now);
        }
        self.dataset(id)
    }

    /// Adds a calculated column, or changes its formula when it exists.
    pub fn derive_column(&self, id: &str, name: &str, expression: &str) -> Result<DatasetInfo> {
        let name = name.trim();
        let info = self.dataset(id)?;
        let mut recipe = info.recipe;
        let step = TransformStep::Derive { name: name.into(), expression: expression.trim().into() };
        let old = recipe.iter().position(|s| matches!(s, TransformStep::Derive { name: n, .. } if n.trim() == name)).filter(|i| *i >= tail(&recipe));
        match old {
            Some(i) => recipe[i] = step,
            None if info.columns.iter().any(|c| c.name == name) => return Err(StatError::invalid(tf!("Ya existe una columna llamada «{}».", name))),
            None => recipe.push(step),
        }
        self.set_recipe(id, recipe)
    }

    /// Checks a formula. `name` is the column being changed, which cannot use
    /// itself nor those that come after it.
    pub fn check_formula(&self, id: &str, name: Option<&str>, expression: &str) -> Result<FormulaPreview> {
        let entry = self.entry(id)?;
        let at = entry.recipe.iter().position(|s| matches!(s, TransformStep::Derive { name: n, .. } if Some(n.trim()) == name)).filter(|i| *i >= tail(&entry.recipe));
        let frame = match at {
            Some(i) => self.compute(&DatasetEntry { recipe: entry.recipe[..i].to_vec(), ..entry })?,
            None => self.frame(id)?,
        };
        let column = Formula::parse(expression, &frame.get_column_names().iter().map(|n| n.to_string()).collect::<Vec<_>>())?.column("v", &frame)?;
        let kind = stataxis_io::convert::kind_of(column.dtype());
        let one = stataxis_io::set_column(&DataFrame::default(), column.head(Some(5)))?;
        Ok(FormulaPreview { kind, sample: stataxis_io::convert::page(&one, 0, 5)?.into_iter().map(|r| r.into_iter().next().unwrap_or_default()).collect() })
    }

    /// Rows that meet a condition and rows in the table.
    pub fn check_filter(&self, id: &str, condition: &str) -> Result<[usize; 2]> {
        let f = self.frame(id)?;
        Ok([formula::select(&f, condition)?.height(), f.height()])
    }

    /// Distinct values of one or more columns, with their number of rows.
    pub fn levels(&self, id: &str, columns: &[String]) -> Result<Vec<(Vec<String>, usize)>> {
        reshape::combinations(&self.frame(id)?, columns, 200)
    }

    pub fn box_cox(&self, id: &str, column: &str) -> Result<stataxis_stats::transform::BoxCox> {
        let t = stataxis_io::convert::to_table(&self.frame(id)?, &[column.to_string()])?;
        stataxis_stats::transform::estimate(&t.numeric_clean(column)?)
    }

    /// Cells where a text appears, up to a thousand, and how many there are.
    pub fn find(&self, id: &str, search: &Search) -> Result<(Vec<(usize, usize)>, usize)> {
        reshape::find(&self.frame(id)?, search, 1_000)
    }

    pub fn reshape(&self, id: &str, how: &Reshape, name: Option<String>) -> Result<DatasetInfo> {
        let d = self.dataset(id)?;
        let f = self.frame(id)?;
        let (out, suffix) = match how {
            Reshape::Stack { columns, keep, value, label } => {
                let or = |v: &Option<String>, d: &str| v.as_deref().map(str::trim).filter(|v| !v.is_empty()).map_or_else(|| self.say(d), str::to_string);
                (reshape::stack(&f, columns, keep, &or(value, t!("valor")), &or(label, t!("columna")))?, t!("apilada"))
            }
            Reshape::Unstack { label, value, keep } => (reshape::unstack(&f, label, value, keep)?, t!("desapilada")),
            Reshape::Copy { condition } if condition.trim().is_empty() => (f, t!("copia")),
            Reshape::Copy { condition } => (formula::select(&f, condition)?, t!("selección")),
        };
        if out.height() == 0 {
            return Err(StatError::invalid(t!("La selección de filas no deja ningún dato.")));
        }
        self.add_table(name.or_else(|| Some(format!("{} ({})", d.name, self.say(suffix)))), out, None)
    }

    pub fn export_table(&self, id: &str, path: &std::path::Path, xlsx: bool) -> Result<()> {
        let f = self.frame(id)?;
        let name = self.dataset(id)?.name;
        stataxis_core::i18n::with(self.lang(), || if xlsx { stataxis_io::export::xlsx(&f, &name, path) } else { stataxis_io::export::csv(&f, path, self.lang()) })
    }

    /// Columns that a result can add to its table, such as the residuals.
    pub fn savable(&self, result: &str) -> Result<Vec<(String, String)>> {
        Ok(crate::run::savable(&*self.result(result)?).into_iter().map(|(k, l)| (k.into(), self.say(l))).collect())
    }

    /// Writes the chosen columns of a result next to its data. The rows that
    /// were left out stay empty.
    pub fn save_columns(&self, result: &str, which: &[String]) -> Result<DatasetInfo> {
        let r = self.result(result)?;
        let id = r.dataset_id.clone().ok_or_else(|| StatError::invalid(t!("Este resultado no procede de una tabla.")))?;
        if self.is_stale(&r) {
            return Err(StatError::invalid(t!("Los datos han cambiado después de este cálculo. Recalcula el resultado antes de guardar sus columnas.")));
        }
        let names: Vec<String> = self.dataset(&id)?.columns.into_iter().map(|c| c.name).collect();
        let frame = self.frame(&id)?;
        let kept: Vec<usize> = match &r.filter {
            Some(f) => Formula::parse(f, &names)?.mask(&frame)?.iter().enumerate().filter(|(_, m)| **m).map(|(i, _)| i).collect(),
            None => (0..frame.height()).collect(),
        };
        let table = stataxis_io::convert::to_table(&reshape::take(&frame, &kept)?, &mentioned(&r.params, &names))?;
        let ctx = RunContext::new(r.seed);
        let (rows, columns) = crate::run::columns(&r, &table, &ctx)?;
        let before = self.snapshot(&id)?;
        let split = tail(&before.recipe);
        let mut base = self.compute(&DatasetEntry { recipe: before.recipe[..split].to_vec(), ..self.entry(&id)? })?;
        let mut taken = names;
        for (_, label, values) in columns.into_iter().filter(|c| which.iter().any(|w| w == c.0)) {
            let label = self.say(label);
            let mut name = label.clone();
            for i in 2.. {
                if !taken.contains(&name) {
                    break;
                }
                name = format!("{label}_{i}");
            }
            taken.push(name.clone());
            let mut all: Vec<Option<f64>> = vec![None; frame.height()];
            for (r, v) in rows.iter().zip(&values) {
                all[kept[*r]] = v.is_finite().then_some(*v);
            }
            base = stataxis_io::set_column(&base, stataxis_io::numeric_series(&name, all))?;
        }
        self.replace_table(&id, before, base, self.entry(&id)?.recipe[split..].to_vec())
    }

    pub fn copy_cells(&self, id: &str, row: usize, column: usize, rows: usize, columns: usize, header: bool) -> Result<String> {
        edit::copy(&self.frame(id)?, row, column, rows, columns, header, self.lang())
    }

    // ------------------------------------------------- results and their data

    /// Identifies the data that an analysis reads: its columns and the filter.
    pub(super) fn fingerprint(&self, id: &str, params: &Value, filter: Option<&str>) -> Result<String> {
        let names: Vec<String> = self.dataset(id)?.columns.into_iter().map(|c| c.name).collect();
        let mut used = mentioned(params, &names);
        if let Some(f) = filter {
            used.extend(Formula::parse(f, &names)?.columns().iter().cloned());
        }
        let mut h = 0u64;
        for c in &used {
            h = mix(mix(h, text_hash(c)), self.column_hash(id, c)?);
        }
        // An analysis without columns, such as a count, depends on the rows.
        Ok(format!("{:016x}", mix(h, self.dataset(id)?.rows as u64)))
    }

    fn column_hash(&self, id: &str, column: &str) -> Result<u64> {
        if let Some(h) = lock(&self.0.hashes).get(id).and_then(|c| c.get(column)) {
            return Ok(*h);
        }
        let h = hash(&to_column(stataxis_io::convert::get(&self.frame(id)?, column)?)?);
        lock(&self.0.hashes).entry(id.into()).or_default().insert(column.into(), h);
        Ok(h)
    }

    /// Whether the data have changed since the result was computed.
    pub fn is_stale(&self, r: &ResultRecord) -> bool {
        let (Some(id), Some(mark)) = (&r.dataset_id, &r.fingerprint) else { return false };
        match self.dataset(id) {
            Ok(d) if d.error.is_none() => self.fingerprint(id, &r.params, r.filter.as_deref()).map_or(true, |now| now != *mark),
            _ => false,
        }
    }
}

fn mix(h: u64, v: u64) -> u64 {
    let mut x = (h ^ v).wrapping_add(0x9e37_79b9_7f4a_7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

fn text_hash(s: &str) -> u64 {
    s.bytes().fold(s.len() as u64, |h, b| mix(h, u64::from(b)))
}

/// Stable between versions, because it is written in the project file.
fn hash(c: &Column) -> u64 {
    match &c.data {
        ColumnData::Numeric(v) => v.iter().fold(1, |h, x| mix(h, if x.is_nan() { 1 } else { (x + 0.0).to_bits() })),
        ColumnData::Categorical { codes, levels } => {
            let l: Vec<u64> = levels.iter().map(|s| text_hash(s)).collect();
            codes.iter().fold(2, |h, c| mix(h, l.get(*c as usize).copied().unwrap_or(1)))
        }
        ColumnData::Datetime(v) => v.iter().fold(3, |h, x| mix(h, x.map_or(1, |x| x as u64))),
    }
}
