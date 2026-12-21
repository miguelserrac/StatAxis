//! Workspace state: datasets, results, jobs, memory and project.

use crate::access::AccessPolicy;
use crate::run::{data_need, execute, mentioned, Data};
use rayon::ThreadPool;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use stataxis_core::compute::{build_pool, default_threads};
use stataxis_core::events::now_ms;
use stataxis_core::memory::{process_memory_bytes, DEFAULT_BUDGET_BYTES};
use stataxis_core::project::{DatasetEntry, ReportBlock, SavedModel};
use stataxis_core::recipe::JoinSpec;
use stataxis_core::{
    AppEvent, Chart, ChartData, DataSource, EventBus, LineSeries, MemoryBudget, Origin, PointSet, ProjectManifest, Result, ResultRecord,
    RunContext, StatError, TransformStep, DEFAULT_SEED,
};
use stataxis_io::convert::{page, to_f64, to_table};
use stataxis_io::join::JoinPreview;
use stataxis_io::profile::{ColumnProfile, ColumnSchema};
use stataxis_io::DataFrame;
use stataxis_risk::input::{Curve, InputDistribution};
use std::collections::HashMap;
use std::panic::AssertUnwindSafe;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock};
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

/// Unpinned results kept in memory.
const MAX_RESULTS: usize = 200;

#[derive(Debug, Clone, Serialize)]
pub struct DatasetInfo {
    pub id: String,
    pub name: String,
    pub source: DataSource,
    pub recipe: Vec<TransformStep>,
    pub steps: Vec<String>,
    pub rows: usize,
    pub columns: Vec<ColumnSchema>,
    pub bytes: usize,
    /// Whether it is currently in memory; it is reloaded on demand otherwise.
    pub loaded: bool,
    /// Why it could not be read when the project was opened.
    pub error: Option<String>,
}

struct Dataset {
    entry: DatasetEntry,
    rows: usize,
    columns: Vec<ColumnSchema>,
    bytes: usize,
    error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ResultSummary {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub subtitle: String,
    pub dataset_name: Option<String>,
    pub origin: Origin,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct MemoryInfo {
    pub cache: usize,
    pub budget: usize,
    pub process: usize,
    pub loaded: usize,
}

/// Editable part of the project, owned by the interface.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProjectState {
    pub name: String,
    pub seed: u64,
    #[serde(default)]
    pub models: Vec<SavedModel>,
    #[serde(default)]
    pub report: Vec<ReportBlock>,
    #[serde(default)]
    pub notes: String,
}

impl Default for ProjectState {
    fn default() -> Self {
        Self { name: "Proyecto sin título".into(), seed: DEFAULT_SEED, models: vec![], report: vec![], notes: String::new() }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct RunRequest {
    pub kind: String,
    pub params: Value,
    #[serde(default)]
    pub dataset_id: Option<String>,
    #[serde(default)]
    pub seed: Option<u64>,
    /// Identifier used to report progress and to cancel.
    #[serde(default)]
    pub job_id: Option<String>,
    /// Result that this run supersedes.
    #[serde(default)]
    pub replace: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct FittedInput {
    pub label: String,
    pub description: String,
    pub aic: f64,
    pub distribution: InputDistribution,
    pub curve: Curve,
}

struct Inner {
    datasets: Mutex<Vec<Dataset>>,
    /// Serialises the operations that change the list of datasets.
    editing: Mutex<()>,
    frames: Mutex<MemoryBudget<DataFrame>>,
    profiles: Mutex<HashMap<String, Arc<Vec<ColumnProfile>>>>,
    results: Mutex<Vec<Arc<ResultRecord>>>,
    project: Mutex<(ProjectState, i64)>,
    jobs: Mutex<HashMap<String, CancellationToken>>,
    pool: RwLock<Arc<ThreadPool>>,
    access: RwLock<AccessPolicy>,
    events: EventBus,
}

#[derive(Clone)]
pub struct Engine(Arc<Inner>);

/// A panic while holding a lock leaves plain data behind, never a broken invariant.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn new_id(prefix: &str) -> String {
    let id = uuid::Uuid::new_v4().simple().to_string();
    format!("{prefix}_{}", &id[..12])
}

/// Turns a panic inside a numeric library into an ordinary error.
fn guarded<T>(f: impl FnOnce() -> Result<T>) -> Result<T> {
    std::panic::catch_unwind(AssertUnwindSafe(f)).unwrap_or_else(|p| {
        let text = p.downcast_ref::<String>().cloned().or_else(|| p.downcast_ref::<&str>().map(|s| (*s).to_string()));
        tracing::error!("panic in computation: {text:?}");
        Err(StatError::Internal(text.unwrap_or_else(|| "fallo inesperado del cálculo".into())))
    })
}

fn base_key(id: &str) -> String {
    format!("{id}/base")
}

impl Engine {
    pub fn new() -> Result<Self> {
        Self::with_limits(DEFAULT_BUDGET_BYTES, default_threads())
    }

    pub fn with_limits(budget: usize, threads: usize) -> Result<Self> {
        Ok(Self(Arc::new(Inner {
            datasets: Mutex::default(),
            editing: Mutex::default(),
            frames: Mutex::new(MemoryBudget::new(budget)),
            profiles: Mutex::default(),
            results: Mutex::default(),
            project: Mutex::new((ProjectState::default(), now_ms())),
            jobs: Mutex::default(),
            pool: RwLock::new(Arc::new(build_pool(threads)?)),
            access: RwLock::default(),
            events: EventBus::default(),
        })))
    }

    pub fn events(&self) -> &EventBus {
        &self.0.events
    }

    pub fn log(&self, level: &str, message: impl Into<String>) {
        self.0.events.publish(AppEvent::Log { level: level.into(), message: message.into(), at: now_ms() });
    }

    pub fn access(&self) -> AccessPolicy {
        self.0.access.read().unwrap_or_else(PoisonError::into_inner).clone()
    }

    pub fn set_access(&self, policy: AccessPolicy) {
        *self.0.access.write().unwrap_or_else(PoisonError::into_inner) = policy;
    }

    fn pool(&self) -> Arc<ThreadPool> {
        self.0.pool.read().unwrap_or_else(PoisonError::into_inner).clone()
    }

    pub fn set_threads(&self, threads: usize) -> Result<()> {
        let pool = Arc::new(build_pool(threads.clamp(1, 64))?);
        *self.0.pool.write().unwrap_or_else(PoisonError::into_inner) = pool;
        Ok(())
    }

    // ------------------------------------------------------------- memory

    pub fn memory(&self) -> MemoryInfo {
        let f = lock(&self.0.frames);
        MemoryInfo { cache: f.used(), budget: f.budget(), process: process_memory_bytes(), loaded: f.len() }
    }

    pub fn set_budget(&self, bytes: usize) {
        lock(&self.0.frames).set_budget(bytes);
        self.0.events.publish(AppEvent::DatasetsChanged);
    }

    /// Empties the cache; datasets are read again when needed.
    pub fn release_memory(&self) -> usize {
        let freed = lock(&self.0.frames).clear();
        lock(&self.0.profiles).clear();
        self.0.events.publish(AppEvent::DatasetsChanged);
        freed
    }

    // ----------------------------------------------------------- datasets

    pub fn datasets(&self) -> Vec<DatasetInfo> {
        let frames = lock(&self.0.frames);
        lock(&self.0.datasets).iter().map(|d| info(d, frames.contains(&d.entry.id))).collect()
    }

    /// Accepts an identifier or a name.
    pub fn dataset(&self, key: &str) -> Result<DatasetInfo> {
        let all = self.datasets();
        let found = all.iter().find(|d| d.id == key).or_else(|| all.iter().find(|d| d.name == key));
        found.cloned().ok_or_else(|| StatError::NotFound(format!("el conjunto de datos «{key}»")))
    }

    /// The given dataset, or the only one there is.
    pub fn dataset_or_only(&self, key: Option<&str>) -> Result<DatasetInfo> {
        if let Some(k) = key.filter(|k| !k.is_empty()) {
            return self.dataset(k);
        }
        let mut all = self.datasets();
        match all.len() {
            1 => Ok(all.remove(0)),
            0 => Err(StatError::invalid("No hay ningún conjunto de datos cargado.")),
            _ => Err(StatError::invalid("Hay varios conjuntos de datos: indica cuál quieres usar.")),
        }
    }

    pub fn load(&self, source: DataSource, name: Option<String>, recipe: Vec<TransformStep>) -> Result<DatasetInfo> {
        let _edit = lock(&self.0.editing);
        let name = self.free_name(name.filter(|n| !n.trim().is_empty()).unwrap_or_else(|| default_name(&source)));
        let entry = DatasetEntry { id: new_id("ds"), name, source, recipe };
        let frame = self.compute(&entry)?;
        let d = describe(entry, &frame);
        let out = info(&d, true);
        self.store(&out.id, frame);
        lock(&self.0.datasets).push(d);
        self.log("info", format!("Cargado «{}»: {} filas y {} columnas.", out.name, out.rows, out.columns.len()));
        self.0.events.publish(AppEvent::DatasetsChanged);
        Ok(out)
    }

    fn free_name(&self, name: String) -> String {
        let all = lock(&self.0.datasets);
        let taken = |n: &str| all.iter().any(|d| d.entry.name == n);
        if !taken(&name) {
            return name;
        }
        (2..).map(|i| format!("{name} ({i})")).find(|n| !taken(n)).unwrap_or(name)
    }

    /// Reads the source and applies the recipe.
    fn compute(&self, e: &DatasetEntry) -> Result<DataFrame> {
        let base = lock(&self.0.frames).get(&base_key(&e.id));
        guarded(|| {
            let base = match base {
                Some(b) => b,
                None => stataxis_io::load::load(&e.source, &|id| self.frame(id))?,
            };
            if e.recipe.is_empty() {
                return Ok(base);
            }
            let out = stataxis_io::recipe::apply(&base, &e.recipe)?;
            // Kept so that editing the recipe does not read the file again.
            self.store(&base_key(&e.id), base);
            Ok(out)
        })
    }

    fn store(&self, key: &str, frame: DataFrame) {
        let bytes = stataxis_io::estimated_bytes(&frame);
        lock(&self.0.frames).insert(key, frame, bytes);
    }

    /// Data of a dataset, read again if it had been evicted.
    pub fn frame(&self, id: &str) -> Result<DataFrame> {
        if let Some(f) = lock(&self.0.frames).get(id) {
            return Ok(f);
        }
        let entry = lock(&self.0.datasets)
            .iter()
            .find(|d| d.entry.id == id)
            .map(|d| d.entry.clone())
            .ok_or_else(|| StatError::NotFound(format!("el conjunto de datos «{id}»")))?;
        let frame = self.compute(&entry)?;
        self.store(id, frame.clone());
        if let Some(d) = lock(&self.0.datasets).iter_mut().find(|d| d.entry.id == id) {
            *d = describe(entry, &frame);
        }
        Ok(frame)
    }

    /// Joins built on a dataset, directly or through other joins, in order.
    fn dependents(&self, id: &str) -> Vec<DatasetEntry> {
        let all = lock(&self.0.datasets);
        let mut found: Vec<DatasetEntry> = Vec::new();
        for d in all.iter() {
            if let DataSource::Join { left, right, .. } = &d.entry.source {
                if [left, right].into_iter().any(|s| s == id || found.iter().any(|f| f.id == *s)) {
                    found.push(d.entry.clone());
                }
            }
        }
        found
    }

    /// Replaces the recipe. Nothing changes if any step or dependent join fails.
    pub fn set_recipe(&self, id: &str, recipe: Vec<TransformStep>) -> Result<DatasetInfo> {
        self.edit(id, |e| e.recipe = recipe, false)
    }

    /// Points a dataset to another file, keeping its recipe.
    pub fn set_source(&self, id: &str, source: DataSource) -> Result<DatasetInfo> {
        if matches!(source, DataSource::Join { .. }) {
            return Err(StatError::invalid("El origen debe ser un archivo o un conjunto de muestra."));
        }
        self.edit(id, |e| e.source = source, true)
    }

    fn edit(&self, id: &str, change: impl FnOnce(&mut DatasetEntry), reread: bool) -> Result<DatasetInfo> {
        let _edit = lock(&self.0.editing);
        let old = lock(&self.0.datasets).iter().find(|d| d.entry.id == id).map(|d| d.entry.clone()).ok_or_else(|| StatError::NotFound(format!("el conjunto de datos «{id}»")))?;
        let mut entry = old.clone();
        change(&mut entry);
        let old_frame = lock(&self.0.frames).get(id);
        // Without a recipe the data in memory is the source itself.
        if let (true, false, Some(f)) = (old.recipe.is_empty(), reread, &old_frame) {
            self.store(&base_key(id), f.clone());
        }
        if reread {
            lock(&self.0.frames).remove(&base_key(id));
        }
        let frame = self.compute(&entry)?;
        let affected = self.dependents(id);
        let updated = describe(entry, &frame);
        let out = info(&updated, true);
        let replace = |d: Dataset| {
            if let Some(slot) = lock(&self.0.datasets).iter_mut().find(|s| s.entry.id == d.entry.id) {
                *slot = d;
            }
        };
        self.store(id, frame);
        replace(updated);
        for j in &affected {
            lock(&self.0.frames).remove(&j.id);
            lock(&self.0.frames).remove(&base_key(&j.id));
        }
        for j in &affected {
            if let Err(e) = self.frame(&j.id) {
                // Undo: the previous state is computed again on demand.
                for k in affected.iter().map(|a| a.id.as_str()).chain([id]) {
                    lock(&self.0.frames).remove(k);
                    lock(&self.0.frames).remove(&base_key(k));
                }
                if let Some(d) = lock(&self.0.datasets).iter_mut().find(|d| d.entry.id == id) {
                    d.entry = old;
                }
                self.frame(id)?;
                return Err(StatError::invalid(format!("El cambio rompe el cruce «{}»: {e}", j.name)));
            }
        }
        {
            let mut profiles = lock(&self.0.profiles);
            profiles.remove(id);
            affected.iter().for_each(|j| {
                profiles.remove(&j.id);
            });
        }
        self.0.events.publish(AppEvent::DatasetsChanged);
        Ok(out)
    }

    pub fn rename(&self, id: &str, name: &str) -> Result<()> {
        let name = name.trim();
        if name.is_empty() {
            return Err(StatError::invalid("El nombre no puede estar vacío."));
        }
        let mut all = lock(&self.0.datasets);
        if all.iter().any(|d| d.entry.name == name && d.entry.id != id) {
            return Err(StatError::invalid(format!("Ya existe un conjunto llamado «{name}».")));
        }
        let d = all.iter_mut().find(|d| d.entry.id == id).ok_or_else(|| StatError::NotFound(format!("el conjunto de datos «{id}»")))?;
        d.entry.name = name.into();
        drop(all);
        self.0.events.publish(AppEvent::DatasetsChanged);
        Ok(())
    }

    /// Removes a dataset from the project; the file is not touched.
    pub fn unload(&self, id: &str) -> Result<()> {
        let _edit = lock(&self.0.editing);
        if let Some(d) = self.dependents(id).first() {
            return Err(StatError::invalid(format!("«{}» se construye con este conjunto. Quítalo antes.", d.name)));
        }
        let mut all = lock(&self.0.datasets);
        let before = all.len();
        all.retain(|d| d.entry.id != id);
        if all.len() == before {
            return Err(StatError::NotFound(format!("el conjunto de datos «{id}»")));
        }
        drop(all);
        {
            let mut frames = lock(&self.0.frames);
            frames.remove(id);
            frames.remove(&base_key(id));
        }
        lock(&self.0.profiles).remove(id);
        self.0.events.publish(AppEvent::DatasetsChanged);
        Ok(())
    }

    pub fn join(&self, left: &str, right: &str, spec: JoinSpec, name: Option<String>) -> Result<DatasetInfo> {
        let (l, r) = (self.dataset(left)?, self.dataset(right)?);
        let name = name.filter(|n| !n.trim().is_empty()).unwrap_or_else(|| format!("{} + {}", l.name, r.name));
        self.load(DataSource::Join { left: l.id, right: r.id, spec }, Some(name), vec![])
    }

    pub fn join_preview(&self, left: &str, right: &str, spec: &JoinSpec, rows: usize) -> Result<JoinPreview> {
        let (l, r) = (self.frame(&self.dataset(left)?.id)?, self.frame(&self.dataset(right)?.id)?);
        guarded(|| stataxis_io::join::preview(&l, &r, spec, rows.min(100)))
    }

    pub fn rows(&self, id: &str, offset: usize, limit: usize) -> Result<Vec<Vec<Value>>> {
        page(&self.frame(id)?, offset, limit)
    }

    pub fn profile(&self, id: &str) -> Result<Arc<Vec<ColumnProfile>>> {
        if let Some(p) = lock(&self.0.profiles).get(id) {
            return Ok(p.clone());
        }
        let frame = self.frame(id)?;
        let p = Arc::new(self.pool().install(|| guarded(|| stataxis_io::profile::profile(&frame)))?);
        lock(&self.0.profiles).insert(id.into(), p.clone());
        Ok(p)
    }

    /// Scatter plot of two columns with their least-squares line.
    pub fn scatter(&self, id: &str, x: &str, y: &str) -> Result<Chart> {
        let f = self.frame(id)?;
        let (a, b) = (to_f64(stataxis_io::convert::get(&f, x)?)?, to_f64(stataxis_io::convert::get(&f, y)?)?);
        let (a, b): (Vec<f64>, Vec<f64>) = a.into_iter().zip(b).filter(|(a, b)| a.is_finite() && b.is_finite()).unzip();
        let n = a.len() as f64;
        if a.len() < 3 {
            return Err(StatError::insufficient("el diagrama de dispersión", 3, a.len()));
        }
        let (ma, mb) = (a.iter().sum::<f64>() / n, b.iter().sum::<f64>() / n);
        let sxx: f64 = a.iter().map(|v| (v - ma).powi(2)).sum();
        let sxy: f64 = a.iter().zip(&b).map(|(u, v)| (u - ma) * (v - mb)).sum();
        let mut lines = vec![];
        if sxx > 0.0 {
            let (lo, hi) = a.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), v| (l.min(*v), h.max(*v)));
            let at = |v: f64| mb + sxy / sxx * (v - ma);
            lines.push(LineSeries::new("Recta de mínimos cuadrados", &[lo, hi], &[at(lo), at(hi)]));
        }
        let data = ChartData::Scatter { points: vec![PointSet::new("Observaciones", &a, &b)], lines, bands: vec![], markers: vec![], vectors: vec![] };
        Ok(Chart::new("scatter", format!("{y} frente a {x}"), data).labels(x, y))
    }

    /// Candidate input distributions for a column, best first.
    pub fn fit_input(&self, id: &str, column: &str) -> Result<Vec<FittedInput>> {
        let f = self.frame(id)?;
        let values: Vec<f64> = to_f64(stataxis_io::convert::get(&f, column)?)?.into_iter().filter(|v| v.is_finite()).collect();
        let fits = self.pool().install(|| guarded(|| stataxis_stats::fit::fit_all(&values, &stataxis_stats::fit::Family::ALL)))?;
        fits.into_iter()
            .map(|r| {
                let distribution = InputDistribution::from(r.distribution.clone());
                Ok(FittedInput { label: r.distribution.family().label().into(), description: r.distribution.describe(), aic: r.aic, curve: distribution.curve()?, distribution })
            })
            .collect()
    }

    // ----------------------------------------------------------- analyses

    /// Runs an analysis on the bounded pool and stores its result.
    pub fn run(&self, request: RunRequest, origin: Origin, cancel: CancellationToken) -> Result<Arc<ResultRecord>> {
        let need = data_need(&request.kind)?;
        let given = request.dataset_id.as_deref().filter(|d| !d.is_empty());
        let dataset = match need {
            Data::Required => Some(self.dataset_or_only(given)?),
            Data::Optional => given.map(|d| self.dataset(d)).transpose()?,
            Data::None => None,
        };
        let seed = request.seed.unwrap_or_else(|| lock(&self.0.project).0.seed);
        let job = request.job_id.clone().unwrap_or_else(|| new_id("job"));
        let progress = {
            let (events, job) = (self.0.events.clone(), job.clone());
            let last = Mutex::new(None::<Instant>);
            Arc::new(move |fraction: f64, message: &str| {
                let mut last = lock(&last);
                if last.is_none_or(|t| t.elapsed() > Duration::from_millis(80)) {
                    *last = Some(Instant::now());
                    events.publish(AppEvent::Progress { job_id: job.clone(), fraction, message: message.into() });
                }
            })
        };
        let ctx = RunContext::new(seed).with_cancel(cancel.clone()).with_progress(progress);
        lock(&self.0.jobs).insert(job.clone(), cancel);
        let start = Instant::now();
        let outcome = (|| {
            let table = match &dataset {
                Some(d) => {
                    let names: Vec<String> = d.columns.iter().map(|c| c.name.clone()).collect();
                    let used = mentioned(&request.params, &names);
                    Some(if used.is_empty() { stataxis_core::Table::new(vec![]) } else { to_table(&self.frame(&d.id)?, &used)? })
                }
                None => None,
            };
            let payload = |id: &str| self.result(id).ok().map(|r| r.result.payload.clone());
            self.pool().install(|| guarded(|| execute(&request.kind, &request.params, table.as_ref(), &payload, &ctx)))
        })();
        lock(&self.0.jobs).remove(&job);
        let result = match outcome {
            Ok(r) => r,
            Err(e) => {
                self.log(if e == StatError::Cancelled { "warn" } else { "error" }, format!("{}: {e}", request.kind));
                return Err(e);
            }
        };
        let replaced = request.replace.filter(|id| !self.is_pinned(id) && self.result(id).is_ok());
        let record = Arc::new(ResultRecord {
            id: replaced.unwrap_or_else(|| new_id("r")),
            kind: request.kind,
            params: request.params,
            dataset_id: dataset.as_ref().map(|d| d.id.clone()),
            dataset_name: dataset.map(|d| d.name),
            seed,
            origin,
            created_at: now_ms(),
            duration_ms: start.elapsed().as_millis() as u64,
            result,
        });
        self.keep(record.clone());
        self.log("info", format!("{} terminado en {} ms (semilla {seed}).", record.result.title, record.duration_ms));
        self.0.events.publish(AppEvent::ResultAdded { result_id: record.id.clone(), kind: record.kind.clone(), title: record.result.title.clone(), origin });
        Ok(record)
    }

    fn keep(&self, record: Arc<ResultRecord>) {
        let pinned = self.pinned();
        let mut all = lock(&self.0.results);
        all.retain(|r| r.id != record.id);
        all.push(record);
        while all.iter().filter(|r| !pinned.contains(&r.id)).count() > MAX_RESULTS {
            match all.iter().position(|r| !pinned.contains(&r.id)) {
                Some(i) => drop(all.remove(i)),
                None => break,
            }
        }
    }

    fn pinned(&self) -> Vec<String> {
        lock(&self.0.project)
            .0
            .report
            .iter()
            .filter_map(|b| match b {
                ReportBlock::Result { result_id, .. } => Some(result_id.clone()),
                _ => None,
            })
            .collect()
    }

    fn is_pinned(&self, id: &str) -> bool {
        self.pinned().iter().any(|p| p == id)
    }

    pub fn cancel(&self, job: &str) -> bool {
        lock(&self.0.jobs).get(job).map(CancellationToken::cancel).is_some()
    }

    pub fn results(&self) -> Vec<ResultSummary> {
        lock(&self.0.results)
            .iter()
            .map(|r| ResultSummary {
                id: r.id.clone(),
                kind: r.kind.clone(),
                title: r.result.title.clone(),
                subtitle: r.result.subtitle.clone(),
                dataset_name: r.dataset_name.clone(),
                origin: r.origin,
                created_at: r.created_at,
            })
            .collect()
    }

    pub fn result(&self, id: &str) -> Result<Arc<ResultRecord>> {
        lock(&self.0.results).iter().find(|r| r.id == id).cloned().ok_or_else(|| StatError::NotFound(format!("el resultado «{id}»")))
    }

    pub fn remove_result(&self, id: &str) -> Result<()> {
        if self.is_pinned(id) {
            return Err(StatError::invalid("El resultado está anclado en el informe. Quítalo del informe antes."));
        }
        lock(&self.0.results).retain(|r| r.id != id);
        self.0.events.publish(AppEvent::ProjectChanged);
        Ok(())
    }

    pub fn focus(&self, id: &str) -> Result<()> {
        self.result(id)?;
        self.0.events.publish(AppEvent::FocusResult { result_id: id.into() });
        Ok(())
    }

    // ------------------------------------------------------------ project

    pub fn project(&self) -> ProjectState {
        lock(&self.0.project).0.clone()
    }

    pub fn set_project(&self, p: ProjectState) {
        lock(&self.0.project).0 = p;
    }

    /// Everything needed to reproduce the work, without the data itself.
    pub fn manifest(&self) -> ProjectManifest {
        let (p, created_at) = lock(&self.0.project).clone();
        let results = lock(&self.0.results);
        let pinned = |b: &ReportBlock| match b {
            ReportBlock::Result { result_id, .. } => results.iter().find(|r| r.id == *result_id).map(|r| (**r).clone()),
            _ => None,
        };
        let mut kept: Vec<ResultRecord> = Vec::new();
        for r in p.report.iter().filter_map(pinned) {
            if !kept.iter().any(|k| k.id == r.id) {
                kept.push(r);
            }
        }
        ProjectManifest {
            created_at,
            seed: p.seed,
            datasets: lock(&self.0.datasets).iter().map(|d| d.entry.clone()).collect(),
            models: p.models,
            results: kept,
            report: p.report,
            notes: p.notes,
            ..ProjectManifest::new(p.name)
        }
    }

    pub fn save_project(&self, path: &Path) -> Result<()> {
        self.manifest().save(path)
    }

    pub fn open_project(&self, path: &Path) -> Result<ProjectState> {
        Ok(self.open_manifest(ProjectManifest::load(path)?))
    }

    pub fn new_project(&self) -> ProjectState {
        self.open_manifest(ProjectManifest::new(ProjectState::default().name))
    }

    /// Replaces the workspace. Files that cannot be read stay listed with the reason.
    pub fn open_manifest(&self, m: ProjectManifest) -> ProjectState {
        let _edit = lock(&self.0.editing);
        lock(&self.0.jobs).values().for_each(CancellationToken::cancel);
        lock(&self.0.frames).clear();
        lock(&self.0.profiles).clear();
        lock(&self.0.datasets).clear();
        for entry in m.datasets {
            let d = match self.compute(&entry) {
                Ok(f) => {
                    let d = describe(entry, &f);
                    self.store(&d.entry.id, f);
                    d
                }
                Err(e) => {
                    self.log("error", format!("No se pudo abrir «{}»: {e}", entry.name));
                    Dataset { entry, rows: 0, columns: vec![], bytes: 0, error: Some(e.to_string()) }
                }
            };
            lock(&self.0.datasets).push(d);
        }
        *lock(&self.0.results) = m.results.into_iter().map(Arc::new).collect();
        let state = ProjectState { name: m.name, seed: m.seed, models: m.models, report: m.report, notes: m.notes };
        *lock(&self.0.project) = (state.clone(), m.created_at);
        self.0.events.publish(AppEvent::DatasetsChanged);
        self.0.events.publish(AppEvent::ProjectChanged);
        state
    }

    /// Report notebook, or the given results in order.
    pub fn document(&self, results: &[String], title: Option<&str>) -> Result<stataxis_report::Document> {
        let mut d = if results.is_empty() {
            stataxis_report::Document::from_project(&self.manifest())
        } else {
            let blocks = results
                .iter()
                .map(|id| Ok(stataxis_report::Block::Result { record: Box::new((*self.result(id)?).clone()), comment: String::new() }))
                .collect::<Result<_>>()?;
            stataxis_report::Document::new(&self.project().name, blocks)
        };
        if let Some(t) = title.filter(|t| !t.trim().is_empty()) {
            d.title = t.into();
        }
        Ok(d)
    }
}

fn default_name(s: &DataSource) -> String {
    match s {
        DataSource::Sample { name, .. } => name.clone(),
        DataSource::Join { .. } => "Cruce".into(),
        other => other.path().and_then(|p| Path::new(p).file_stem()).map_or("Datos".into(), |n| n.to_string_lossy().into_owned()),
    }
}

fn describe(entry: DatasetEntry, f: &DataFrame) -> Dataset {
    Dataset { rows: f.height(), columns: stataxis_io::profile::schema(f), bytes: stataxis_io::estimated_bytes(f), error: None, entry }
}

fn info(d: &Dataset, loaded: bool) -> DatasetInfo {
    DatasetInfo {
        id: d.entry.id.clone(),
        name: d.entry.name.clone(),
        source: d.entry.source.clone(),
        recipe: d.entry.recipe.clone(),
        steps: d.entry.recipe.iter().map(TransformStep::describe).collect(),
        rows: d.rows,
        columns: d.columns.clone(),
        bytes: d.bytes,
        loaded,
        error: d.error.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use stataxis_core::recipe::{Comparison, JoinKind};

    fn sample(e: &Engine, name: &str) -> DatasetInfo {
        e.load(DataSource::Sample { name: name.into(), seed: None }, None, vec![]).unwrap()
    }

    fn request(kind: &str, params: Value) -> RunRequest {
        RunRequest { kind: kind.into(), params, ..Default::default() }
    }

    #[test]
    fn evicted_data_is_read_again() {
        let e = Engine::with_limits(1, 1).unwrap();
        let a = sample(&e, "ventas_retail");
        let b = sample(&e, "ensayo_clinico_ab");
        assert_eq!(e.memory().loaded, 1);
        assert_eq!(e.frame(&a.id).unwrap().height(), a.rows);
        assert_eq!(sample(&e, "ventas_retail").name, "ventas_retail (2)");
        assert!(e.release_memory() > 0);
        assert_eq!(e.memory().cache, 0);
        assert_eq!(e.rows(&b.id, 0, 5).unwrap().len(), 5);
    }

    #[test]
    fn recipes_are_reversible_and_propagate_to_joins() {
        let e = Engine::new().unwrap();
        let a = sample(&e, "ensayo_clinico_ab");
        let key = a.columns[0].name.clone();
        let spec = JoinSpec { kind: JoinKind::Inner, left_on: vec![key.clone()], right_on: vec![key.clone()] };
        let b = sample(&e, "ensayo_clinico_ab");
        let j = e.join(&a.id, &b.id, spec, None).unwrap();
        assert_eq!(j.rows, a.rows);
        let filter = TransformStep::Dedupe { columns: vec![a.columns.iter().find(|c| c.kind == stataxis_io::convert::ColumnKind::Text && c.name != key).unwrap().name.clone()] };
        let changed = e.set_recipe(&a.id, vec![filter]).unwrap();
        assert!(changed.rows < a.rows);
        assert_eq!(e.dataset(&j.id).unwrap().rows, changed.rows);
        // Dropping the key would break the join, so nothing changes.
        assert!(e.set_recipe(&a.id, vec![TransformStep::Drop { columns: vec![key] }]).is_err());
        assert_eq!(e.dataset(&a.id).unwrap().rows, changed.rows);
        assert_eq!(e.dataset(&a.id).unwrap().recipe.len(), 1);
        assert!(e.unload(&a.id).is_err());
        assert_eq!(e.set_recipe(&a.id, vec![]).unwrap().rows, a.rows);
        e.unload(&j.id).unwrap();
        e.unload(&a.id).unwrap();
        assert_eq!(e.datasets().len(), 1);
    }

    #[test]
    fn runs_are_reproducible_and_survive_a_project_file() {
        let e = Engine::new().unwrap();
        let d = sample(&e, "ventas_retail");
        let numeric: Vec<String> = d.columns.iter().filter(|c| c.kind == stataxis_io::convert::ColumnKind::Number).map(|c| c.name.clone()).collect();
        let r = e.run(request("stats.describe", json!({ "columns": numeric })), Origin::Gui, CancellationToken::new()).unwrap();
        let km = json!({ "columns": numeric, "k": 3 });
        let a = e.run(request("models.cluster", km.clone()), Origin::Gui, CancellationToken::new()).unwrap();
        let b = e.run(request("models.cluster", km), Origin::Mcp, CancellationToken::new()).unwrap();
        assert_eq!(serde_json::to_string(&a.result).unwrap(), serde_json::to_string(&b.result).unwrap());

        let filter = TransformStep::Filter { column: numeric[0].clone(), cmp: Comparison::NotNull, value: Value::Null };
        e.set_recipe(&d.id, vec![filter]).unwrap();
        e.set_project(ProjectState { name: "Prueba".into(), seed: 5, report: vec![ReportBlock::Result { id: "b1".into(), result_id: r.id.clone(), comment: "c".into() }], ..Default::default() });
        assert!(e.remove_result(&r.id).is_err());
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("p.stataxis");
        e.save_project(&path).unwrap();
        let other = Engine::new().unwrap();
        assert_eq!(other.open_project(&path).unwrap(), e.project());
        assert_eq!(other.results().len(), 1);
        assert_eq!(other.dataset(&d.id).unwrap().recipe.len(), 1);
        assert_eq!(other.document(&[], None).unwrap().results().count(), 1);
        let fresh = other.new_project();
        assert!(fresh.report.is_empty() && other.datasets().is_empty() && other.results().is_empty());
    }

    #[test]
    fn missing_files_keep_the_project_usable() {
        let e = Engine::new().unwrap();
        let mut m = ProjectManifest::new("P");
        m.datasets.push(DatasetEntry { id: "ds_x".into(), name: "x".into(), source: DataSource::Parquet { path: "/no/existe.parquet".into() }, recipe: vec![] });
        e.open_manifest(m);
        assert!(e.dataset("ds_x").unwrap().error.is_some());
        let ok = e.set_source("ds_x", DataSource::Sample { name: "ventas_retail".into(), seed: None }).unwrap();
        assert!(ok.error.is_none() && ok.rows > 0);
    }

    #[test]
    fn cancelled_and_invalid_runs() {
        let e = Engine::new().unwrap();
        let ct = CancellationToken::new();
        ct.cancel();
        let risk = serde_json::to_value(stataxis_risk::template::industrial_dcf()).unwrap();
        assert_eq!(e.run(request("risk.monte_carlo", risk), Origin::Gui, ct).unwrap_err(), StatError::Cancelled);
        assert!(e.results().is_empty());
        assert!(e.run(request("stats.describe", json!({ "columns": ["x"] })), Origin::Gui, CancellationToken::new()).is_err());
        sample(&e, "ventas_retail");
        let err = e.run(request("stats.describe", json!({ "columns": ["nada"] })), Origin::Gui, CancellationToken::new()).unwrap_err();
        assert_eq!(err.code(), "column_not_found");
        assert!(e.run(request("stats.describe", json!({})), Origin::Gui, CancellationToken::new()).unwrap_err().to_string().contains("columns"));
        assert!(e.run(request("x", json!({})), Origin::Gui, CancellationToken::new()).is_err());
    }

    #[test]
    fn scatter_and_fitted_inputs() {
        let e = Engine::new().unwrap();
        let d = sample(&e, "dcf_proyecto_industrial");
        let n: Vec<&str> = d.columns.iter().filter(|c| c.kind == stataxis_io::convert::ColumnKind::Number).map(|c| c.name.as_str()).collect();
        assert!(matches!(e.scatter(&d.id, n[0], n[1]).unwrap().data, ChartData::Scatter { lines, .. } if lines.len() == 1));
        let f = e.fit_input(&d.id, n[0]).unwrap();
        assert!(f.windows(2).all(|w| w[0].aic <= w[1].aic) && !f[0].curve.x.is_empty());
    }
}
