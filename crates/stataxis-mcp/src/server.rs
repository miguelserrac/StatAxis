//! MCP server: tools, resources and prompts on top of the engine.

use stataxis_io::edit::TableEdit;
use stataxis_core::{t, tf};
use crate::catalog::catalog;
use crate::engine::design::DesignSpec;
use crate::engine::{Engine, Reshape, RunRequest};
use rmcp::handler::server::router::prompt::PromptRouter;
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{
    CallToolResult, GetPromptResult, Implementation, ListResourceTemplatesResult, ListResourcesResult, ListToolsResult, PaginatedRequestParams, PromptMessage,
    ReadResourceRequestParams, ReadResourceResponse, ReadResourceResult, Resource, ResourceContents, ResourceTemplate, Role, ServerCapabilities,
    ServerConfig,
};
use rmcp::service::RequestContext;
use rmcp::{prompt, prompt_handler, prompt_router, schemars, tool, tool_handler, tool_router, ErrorData, RoleServer, ServerHandler};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use stataxis_core::events::now_ms;
use stataxis_core::i18n::{render_value, Lang};
use stataxis_core::recipe::{JoinKind, JoinSpec};
use stataxis_core::{AppEvent, DataSource, Origin, Result, ResultRecord, StatError, Status, TransformStep};
use stataxis_models::{analysis as models, ts_analysis as series};
use stataxis_optim::{portfolio::PortfolioParams, problem::LinearParams, scenarios::ScenarioParams};
use stataxis_risk::analysis::RiskParams;
use stataxis_stats::analysis as stats;
use std::time::Instant;
use tokio_util::sync::CancellationToken;

/// Hard limit of rows returned in one answer.
pub const MAX_ROWS: usize = 100;

#[derive(Clone)]
pub struct StatServer {
    engine: Engine,
    tool_router: ToolRouter<Self>,
    prompt_router: PromptRouter<Self>,
}

/// Parámetros de un análisis sobre un conjunto de datos.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct Analysis<P> {
    /// Identificador o nombre del conjunto; puede omitirse si solo hay uno cargado.
    #[serde(default)]
    pub dataset_id: Option<String>,
    /// Semilla del generador aleatorio; vacía para usar la del proyecto.
    #[serde(default)]
    pub seed: Option<u64>,
    #[serde(flatten)]
    pub params: P,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct LoadArgs {
    pub source: DataSource,
    /// Nombre con el que se identifica; vacío para usar el del archivo.
    #[serde(default)]
    pub name: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct DatasetArgs {
    /// Identificador o nombre del conjunto de datos.
    pub dataset_id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SampleArgs {
    /// Identificador o nombre del conjunto de datos.
    pub dataset_id: String,
    /// Primera fila (desde 0).
    #[serde(default)]
    pub offset: usize,
    /// Filas devueltas, como máximo 100.
    #[serde(default = "ten")]
    pub limit: usize,
}

fn ten() -> usize {
    10
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct TransformArgs {
    /// Identificador o nombre del conjunto de datos.
    pub dataset_id: String,
    /// Pasos de la receta, en orden.
    pub steps: Vec<TransformStep>,
    /// `true` sustituye la receta completa; `false` añade los pasos al final.
    #[serde(default)]
    pub replace: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct TableCreateArgs {
    /// Nombre de la tabla.
    #[serde(default)]
    pub name: Option<String>,
    /// Nombres de las columnas.
    pub columns: Vec<String>,
    /// Filas de valores, en el orden de las columnas. El tipo se deduce de los datos.
    #[serde(default)]
    pub rows: Vec<Vec<Value>>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct TableEditArgs {
    /// Identificador o nombre del conjunto de datos.
    pub dataset_id: String,
    /// Cambios, en orden. Se aplican todos o ninguno.
    pub edits: Vec<TableEdit>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ReshapeArgs {
    /// Identificador o nombre del conjunto de datos; no cambia.
    pub dataset_id: String,
    pub how: Reshape,
    /// Nombre de la tabla nueva.
    #[serde(default)]
    pub name: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct DesignArgs {
    #[serde(flatten)]
    pub design: DesignSpec,
    /// Nombre de la tabla.
    #[serde(default)]
    pub name: Option<String>,
    /// Solo informa de las corridas y de las propiedades, sin crear la tabla.
    #[serde(default)]
    pub preview: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CatalogArgs {
    /// Análisis del que se quieren los parámetros, como `quality.control`; vacío para ver la lista.
    #[serde(default)]
    pub kind: Option<String>,
    /// Texto que debe aparecer en la lista.
    #[serde(default)]
    pub search: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RunArgs {
    /// Nombre del análisis, según analysis_catalog.
    pub kind: String,
    /// Parámetros del análisis, según analysis_catalog.
    #[serde(default)]
    pub params: serde_json::Map<String, Value>,
    /// Identificador o nombre del conjunto; puede omitirse si solo hay uno cargado.
    #[serde(default)]
    pub dataset_id: Option<String>,
    /// Condición que deben cumplir las filas, como `edad > 30 & grupo = "a"`.
    #[serde(default)]
    pub filter: Option<String>,
    /// Semilla del generador aleatorio; vacía para usar la del proyecto.
    #[serde(default)]
    pub seed: Option<u64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SaveColumnsArgs {
    /// Identificador devuelto por una regresión o un ANOVA.
    pub result_id: String,
    /// Columnas que se añaden a la tabla: residuals, fitted, standardized, leverage o cook; vacío para ver las disponibles.
    #[serde(default)]
    pub columns: Vec<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct JoinArgs {
    /// Conjunto izquierdo.
    pub left: String,
    /// Conjunto derecho.
    pub right: String,
    pub kind: JoinKind,
    /// Columnas clave del conjunto izquierdo.
    pub left_on: Vec<String>,
    /// Columnas clave del derecho; vacío si se llaman igual.
    #[serde(default)]
    pub right_on: Vec<String>,
    #[serde(default)]
    pub name: Option<String>,
    /// Solo informa de las filas que casan, sin crear el conjunto.
    #[serde(default)]
    pub preview: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ResultArgs {
    /// Identificador devuelto por un análisis.
    pub result_id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct DetailArgs {
    /// Identificador devuelto por un análisis.
    pub result_id: String,
    /// Tabla que se pagina; vacía para ver el índice de tablas.
    #[serde(default)]
    pub table: Option<String>,
    #[serde(default)]
    pub offset: usize,
    /// Filas devueltas, como máximo 100.
    #[serde(default = "ten")]
    pub limit: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ReportFormat {
    Html,
    Markdown,
    Json,
    Xlsx,
    Docx,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ReportArgs {
    pub format: ReportFormat,
    /// Ruta absoluta del archivo; la extensión debe corresponder al formato.
    pub path: String,
    /// Resultados que se incluyen; vacío para exportar el informe del proyecto.
    #[serde(default)]
    pub result_ids: Vec<String>,
    #[serde(default)]
    pub title: Option<String>,
    /// Permite sustituir un archivo que ya existe.
    #[serde(default)]
    pub overwrite: bool,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct AuditArgs {
    /// Identificador o nombre del conjunto de datos.
    pub dataset_id: String,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct CompareArgs {
    pub dataset_id: String,
    /// Variable de respuesta numérica.
    pub value: String,
    /// Columna que define los grupos.
    pub group: String,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct DcfArgs {
    /// Descripción del proyecto de inversión.
    pub project: String,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct FormulateArgs {
    /// Descripción del problema en lenguaje natural.
    pub problem: String,
}

/// Shortens an answer to what a client needs to reason about.
pub fn compact(r: &ResultRecord, ui_synced: bool) -> Value {
    let metrics: Vec<Value> = r.result.metrics.iter().take(40).map(|m| json!({ "key": m.key, "label": m.label, "value": m.value, "text": m.value.display(m.format) })).collect();
    let warnings: Vec<Value> = r
        .result
        .assumptions
        .iter()
        .filter(|a| a.status != Status::Ok)
        .take(20)
        .map(|a| {
            json!({ "check": a.name, "status": a.status, "explanation": a.explanation,
                "suggested": a.action.as_ref().map(|q| json!({ "label": q.label, "analysis": q.kind, "params": q.params })) })
        })
        .collect();
    json!({
        "result_id": r.id,
        "title": r.result.title,
        "summary_metrics": metrics,
        "assumptions_warnings": warnings,
        "interpretation_facts": r.result.interpretation.iter().take(20).collect::<Vec<_>>(),
        "tables": r.result.tables.iter().map(|t| json!({ "id": t.id, "title": t.title, "rows": t.rows.len() })).collect::<Vec<_>>(),
        "seed": r.seed,
        "ui_synced": ui_synced,
    })
}

fn details(r: &ResultRecord, table: Option<&str>, offset: usize, limit: usize) -> Result<Value> {
    let Some(id) = table.filter(|t| !t.is_empty()) else {
        return Ok(compact(r, false));
    };
    let t = r.result.tables.iter().find(|t| t.id == id).ok_or_else(|| {
        let ids: Vec<&str> = r.result.tables.iter().map(|t| t.id.as_str()).collect();
        StatError::invalid(tf!("El resultado no tiene la tabla «{}». Disponibles: {}.", id, ids.join(", ")))
    })?;
    let rows: Vec<_> = t.rows.iter().skip(offset).take(limit.clamp(1, MAX_ROWS)).collect();
    let next = offset + rows.len();
    Ok(json!({
        "result_id": r.id, "table": t.id, "title": t.title,
        "columns": t.columns.iter().map(|c| &c.label).collect::<Vec<_>>(),
        "rows": rows, "offset": offset, "total": t.rows.len(),
        "next_offset": (next < t.rows.len()).then_some(next),
    }))
}

fn error_value(e: &StatError, lang: Lang) -> Value {
    let mut v = json!({ "error": e });
    render_value(&mut v, lang);
    v
}

/// Arguments kept in the activity log, shortened.
fn brief(v: Value) -> Value {
    let text = v.to_string();
    if text.len() <= 4_000 {
        v
    } else {
        Value::String(text.chars().take(1_000).chain("…".chars()).collect())
    }
}

impl StatServer {
    /// Runs blocking work off the async threads and reports it to the interface.
    async fn call(&self, tool: &'static str, arguments: Value, work: impl FnOnce(&Engine) -> Result<Value> + Send + 'static) -> CallToolResult {
        let start = Instant::now();
        let engine = self.engine.clone();
        let outcome = tokio::task::spawn_blocking(move || work(&engine)).await.unwrap_or_else(|e| Err(StatError::Internal(e.to_string())));
        let (message, result_id) = match &outcome {
            Ok(v) => (
                v.get("title").or_else(|| v.get("name")).or_else(|| v.get("path")).and_then(Value::as_str).unwrap_or(t!("Completado")).to_string(),
                v.get("result_id").and_then(Value::as_str).map(str::to_string),
            ),
            Err(e) => (e.to_string(), None),
        };
        let (lang, message) = (self.engine.lang(), self.engine.say(message));
        self.engine.events().publish(AppEvent::McpCall {
            tool: tool.into(),
            arguments: brief(arguments),
            ok: outcome.is_ok(),
            message,
            result_id,
            at: now_ms(),
            duration_ms: start.elapsed().as_millis() as u64,
        });
        match outcome {
            Ok(mut v) => {
                render_value(&mut v, lang);
                CallToolResult::structured(v)
            }
            Err(e) => CallToolResult::structured_error(error_value(&e, lang)),
        }
    }

    async fn analyse(&self, tool: &'static str, kind: &'static str, dataset_id: Option<String>, seed: Option<u64>, params: impl Serialize, ct: CancellationToken) -> CallToolResult {
        let params = match serde_json::to_value(params) {
            Ok(p) => p,
            Err(e) => return CallToolResult::structured_error(error_value(&e.into(), self.engine.lang())),
        };
        let mut arguments = params.clone();
        if let (Value::Object(o), Some(d)) = (&mut arguments, &dataset_id) {
            o.insert("dataset_id".into(), d.clone().into());
        }
        self.call(tool, arguments, move |engine| {
            let r = engine.run(RunRequest { kind: kind.into(), params, dataset_id, seed, ..Default::default() }, Origin::Mcp, ct)?;
            Ok(compact(&r, engine.events().has_listeners()))
        })
        .await
    }

    pub fn new(engine: Engine) -> Self {
        Self { engine, tool_router: Self::tool_router(), prompt_router: Self::prompt_router() }
    }

    fn read(&self, uri: &str) -> Result<Value> {
        let missing = || StatError::NotFound(tf!("el recurso «{}»", uri));
        let rest = uri.strip_prefix("stataxis://").ok_or_else(missing)?;
        let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
        let q = |k: &str| query.split('&').filter_map(|p| p.split_once('=')).find(|p| p.0 == k).map(|p| p.1.to_string());
        let number = |k: &str, d: usize| q(k).and_then(|v| v.parse().ok()).unwrap_or(d);
        let parts: Vec<&str> = path.trim_end_matches('/').split('/').collect();
        match parts[..] {
            ["datasets"] => Ok(json!({ "datasets": self.engine.datasets().iter().map(dataset_brief).collect::<Vec<_>>() })),
            ["datasets", id, "schema"] => {
                let d = self.engine.dataset(id)?;
                Ok(json!({ "id": d.id, "name": d.name, "rows": d.rows, "columns": d.columns, "recipe": d.steps }))
            }
            ["datasets", id, "profile"] => profile(&self.engine, id),
            ["results"] => Ok(json!({ "results": self.engine.results() })),
            ["results", id] => details(&*self.engine.result(id)?, q("table").as_deref(), number("offset", 0), number("limit", 50)),
            ["workspace", "state"] => {
                let p = self.engine.project();
                Ok(json!({
                    "project": p.name, "seed": p.seed, "report_blocks": p.report.len(), "memory": self.engine.memory(),
                    "datasets": self.engine.datasets().iter().map(dataset_brief).collect::<Vec<_>>(),
                    "results": self.engine.results(),
                    "interface_open": self.engine.events().has_listeners(),
                }))
            }
            _ => Err(missing()),
        }
    }
}

fn dataset_brief(d: &crate::engine::DatasetInfo) -> Value {
    json!({ "id": d.id, "name": d.name, "rows": d.rows, "columns": d.columns.len(), "recipe_steps": d.recipe.len(), "error": d.error })
}

fn dataset_full(d: &crate::engine::DatasetInfo) -> Value {
    json!({ "dataset_id": d.id, "name": d.name, "rows": d.rows, "columns": d.columns, "recipe": d.steps })
}

fn profile(engine: &Engine, id: &str) -> Result<Value> {
    let d = engine.dataset(id)?;
    let columns: Vec<Value> = engine
        .profile(&d.id)?
        .iter()
        .take(200)
        .map(|c| {
            let top: Vec<_> = if c.numeric.is_none() { c.bin_labels.iter().zip(&c.bins).take(8).map(|(l, n)| json!([l, n])).collect() } else { vec![] };
            let mut v = json!({ "name": c.name, "kind": c.kind, "nulls": c.nulls, "null_share": c.null_share, "distinct": c.distinct });
            if let Some(n) = &c.numeric {
                v["numeric"] = json!(n);
            } else {
                v["frequencies"] = json!(top);
            }
            v
        })
        .collect();
    Ok(json!({ "dataset_id": d.id, "name": d.name, "rows": d.rows, "columns": columns }))
}

#[tool_router]
impl StatServer {
    #[tool(description = t!("Carga un conjunto de datos: CSV/TSV, Parquet, Excel, SQLite (solo lectura) o uno de muestra. Devuelve su identificador y el esquema."))]
    async fn dataset_load(&self, Parameters(a): Parameters<LoadArgs>) -> CallToolResult {
        self.call("dataset_load", json!({ "source": a.source, "name": a.name }), move |e| {
            let mut source = a.source;
            match &mut source {
                DataSource::Csv { path, .. } | DataSource::Parquet { path } | DataSource::Excel { path, .. } | DataSource::Sqlite { path, .. } => {
                    *path = e.access().read(path)?.to_string_lossy().into_owned();
                }
                DataSource::Join { .. } => return Err(StatError::invalid(t!("Usa dataset_join para cruzar conjuntos."))),
                DataSource::Table { .. } => return Err(StatError::invalid(t!("Usa table_create para crear una tabla en el proyecto."))),
                DataSource::Sample { .. } => {}
            }
            Ok(dataset_full(&e.load(source, a.name, vec![])?))
        })
        .await
    }

    #[tool(description = t!("Devuelve unas pocas filas (100 como máximo) para conocer el aspecto de los datos."), annotations(read_only_hint = true))]
    async fn dataset_sample(&self, Parameters(a): Parameters<SampleArgs>) -> CallToolResult {
        self.call("dataset_sample", json!({ "dataset_id": a.dataset_id, "offset": a.offset, "limit": a.limit }), move |e| {
            let d = e.dataset(&a.dataset_id)?;
            let rows = e.rows(&d.id, a.offset, a.limit.clamp(1, MAX_ROWS))?;
            Ok(json!({ "dataset_id": d.id, "name": d.name, "columns": d.columns.iter().map(|c| &c.name).collect::<Vec<_>>(), "rows": rows, "offset": a.offset, "total": d.rows }))
        })
        .await
    }

    #[tool(description = t!("Perfil de cada columna: tipo, ausentes, distintos, estadísticos, asimetría y atípicos."), annotations(read_only_hint = true))]
    async fn dataset_profile(&self, Parameters(a): Parameters<DatasetArgs>) -> CallToolResult {
        self.call("dataset_profile", json!({ "dataset_id": a.dataset_id }), move |e| profile(e, &a.dataset_id)).await
    }

    #[tool(description = t!("Añade pasos a la receta de transformaciones o la sustituye. Es reversible: el archivo original no cambia."))]
    async fn dataset_transform(&self, Parameters(a): Parameters<TransformArgs>) -> CallToolResult {
        self.call("dataset_transform", json!({ "dataset_id": a.dataset_id, "steps": a.steps, "replace": a.replace }), move |e| {
            let d = e.dataset(&a.dataset_id)?;
            let mut recipe = if a.replace { vec![] } else { d.recipe };
            recipe.extend(a.steps);
            Ok(dataset_full(&e.set_recipe(&d.id, recipe)?))
        })
        .await
    }

    #[tool(description = t!("Crea una tabla en el proyecto a partir de columnas y filas de valores."))]
    async fn table_create(&self, Parameters(a): Parameters<TableCreateArgs>) -> CallToolResult {
        let args = json!({ "name": a.name, "columns": a.columns, "rows": a.rows.len() });
        self.call("table_create", args, move |e| {
            let width = a.columns.len();
            let header = a.columns.into_iter().map(Value::from).collect();
            let cells = std::iter::once(header).chain(a.rows).collect();
            Ok(dataset_full(&e.create_table(a.name, Some(width), cells, true)?))
        })
        .await
    }

    #[tool(description = t!("Cambia celdas, filas o columnas de un conjunto. Los datos pasan a guardarse en el proyecto y el archivo original no se modifica. Filas y columnas se numeran desde cero."))]
    async fn table_edit(&self, Parameters(a): Parameters<TableEditArgs>) -> CallToolResult {
        self.call("table_edit", json!({ "dataset_id": a.dataset_id, "edits": a.edits }), move |e| {
            let d = e.dataset(&a.dataset_id)?;
            Ok(dataset_full(&e.edit_table(&d.id, &a.edits)?))
        })
        .await
    }

    #[tool(description = t!("Crea otra tabla a partir de un conjunto: apilar columnas (stack), repartir una columna en varias (unstack) o copiar las filas que cumplen una condición (copy)."))]
    async fn table_reshape(&self, Parameters(a): Parameters<ReshapeArgs>) -> CallToolResult {
        self.call("table_reshape", json!({ "dataset_id": a.dataset_id, "how": a.how, "name": a.name }), move |e| {
            let d = e.dataset(&a.dataset_id)?;
            Ok(dataset_full(&e.reshape(&d.id, &a.how, a.name)?))
        })
        .await
    }

    #[tool(description = t!("Crea la tabla de un diseño de experimentos: factorial, fraccionario, Plackett-Burman, central compuesto, Box-Behnken, mezclas, Taguchi o D-óptimo, con órdenes al azar y columnas para las respuestas. Con preview=true solo informa de sus propiedades."))]
    async fn design_create(&self, Parameters(a): Parameters<DesignArgs>) -> CallToolResult {
        self.call("design_create", json!({ "design": a.design, "name": a.name, "preview": a.preview }), move |e| {
            let p = e.preview_design(&a.design)?;
            let properties: Vec<Value> = p.notes.iter().map(|(k, v)| json!([k, v])).collect();
            if a.preview {
                return Ok(json!({ "runs": p.runs, "factors": p.factors, "properties": properties, "other_runs": p.options, "best_order": p.best.map(|b| b + 1) }));
            }
            let mut v = dataset_full(&e.create_design(&a.design, a.name)?);
            v["properties"] = json!(properties);
            Ok(v)
        })
        .await
    }

    #[tool(description = t!("Cruza dos conjuntos (inner, left, outer o anti). Con preview=true solo informa de las filas que casan."))]
    async fn dataset_join(&self, Parameters(a): Parameters<JoinArgs>) -> CallToolResult {
        let args = json!({ "left": a.left, "right": a.right, "kind": a.kind, "left_on": a.left_on, "right_on": a.right_on, "preview": a.preview });
        self.call("dataset_join", args, move |e| {
            let right_on = if a.right_on.is_empty() { a.left_on.clone() } else { a.right_on };
            let spec = JoinSpec { kind: a.kind, left_on: a.left_on, right_on };
            if a.preview {
                return Ok(serde_json::to_value(e.join_preview(&a.left, &a.right, &spec, 5)?)?);
            }
            Ok(dataset_full(&e.join(&a.left, &a.right, spec, a.name)?))
        })
        .await
    }

    #[tool(description = t!("Quita un conjunto del proyecto y libera su memoria. El archivo original no se borra."))]
    async fn dataset_unload(&self, Parameters(a): Parameters<DatasetArgs>) -> CallToolResult {
        self.call("dataset_unload", json!({ "dataset_id": a.dataset_id }), move |e| {
            let d = e.dataset(&a.dataset_id)?;
            e.unload(&d.id)?;
            Ok(json!({ "unloaded": d.id, "name": d.name }))
        })
        .await
    }

    #[tool(description = t!("Lista de todos los análisis de StatAxis: estadística, calidad, fiabilidad, diseños, modelos, multivariante, econometría, negocio y optimización. Con kind devuelve sus parámetros. Después usa analysis_run."), annotations(read_only_hint = true))]
    async fn analysis_catalog(&self, Parameters(a): Parameters<CatalogArgs>) -> CallToolResult {
        self.call("analysis_catalog", json!({ "kind": a.kind, "search": a.search }), move |_| catalog(a.kind.as_deref(), a.search.as_deref())).await
    }

    #[tool(description = t!("Ejecuta cualquier análisis de analysis_catalog con sus parámetros y, si hace falta, sobre las filas que cumplen una condición."))]
    async fn analysis_run(&self, Parameters(a): Parameters<RunArgs>, c: RequestContext<RoleServer>) -> CallToolResult {
        let args = json!({ "kind": a.kind, "params": a.params, "dataset_id": a.dataset_id, "filter": a.filter, "seed": a.seed });
        self.call("analysis_run", args, move |engine| {
            let r = engine.run(RunRequest { kind: a.kind, params: Value::Object(a.params), dataset_id: a.dataset_id, filter: a.filter, seed: a.seed, ..Default::default() }, Origin::Mcp, c.ct)?;
            Ok(compact(&r, engine.events().has_listeners()))
        })
        .await
    }

    #[tool(description = t!("Descriptivos de columnas numéricas, opcionalmente por grupos."))]
    async fn stats_describe(&self, Parameters(a): Parameters<Analysis<stats::DescribeParams>>, c: RequestContext<RoleServer>) -> CallToolResult {
        self.analyse("stats_describe", "stats.describe", a.dataset_id, a.seed, a.params, c.ct).await
    }

    #[tool(description = t!("Normalidad: Shapiro-Wilk, Jarque-Bera, D'Agostino-Pearson y gráfico Q-Q."))]
    async fn stats_normality(&self, Parameters(a): Parameters<Analysis<stats::NormalityParams>>, c: RequestContext<RoleServer>) -> CallToolResult {
        self.analyse("stats_normality", "stats.normality", a.dataset_id, a.seed, a.params, c.ct).await
    }

    #[tool(description = t!("Ajusta distribuciones por máxima verosimilitud y las ordena por AIC, con KS y Anderson-Darling."))]
    async fn stats_fit_distribution(&self, Parameters(a): Parameters<Analysis<stats::FitParams>>, c: RequestContext<RoleServer>) -> CallToolResult {
        self.analyse("stats_fit_distribution", "stats.fit_distribution", a.dataset_id, a.seed, a.params, c.ct).await
    }

    #[tool(description = t!("Contraste de hipótesis con tamaño del efecto y comprobación de supuestos. Con test=auto elige el contraste adecuado."))]
    async fn stats_hypothesis_test(&self, Parameters(a): Parameters<Analysis<stats::HypothesisParams>>, c: RequestContext<RoleServer>) -> CallToolResult {
        self.analyse("stats_hypothesis_test", "stats.hypothesis_test", a.dataset_id, a.seed, a.params, c.ct).await
    }

    #[tool(description = t!("Matriz de correlación de Pearson, Spearman o Kendall con valores p."))]
    async fn stats_correlation(&self, Parameters(a): Parameters<Analysis<stats::CorrelationParams>>, c: RequestContext<RoleServer>) -> CallToolResult {
        self.analyse("stats_correlation", "stats.correlation", a.dataset_id, a.seed, a.params, c.ct).await
    }

    #[tool(description = t!("Regresión lineal OLS, WLS, Ridge, Lasso o ElasticNet con diagnósticos completos."))]
    async fn model_regression(&self, Parameters(a): Parameters<Analysis<models::RegressionParams>>, c: RequestContext<RoleServer>) -> CallToolResult {
        self.analyse("model_regression", "models.regression", a.dataset_id, a.seed, a.params, c.ct).await
    }

    #[tool(description = t!("Regresión logística binaria: odds ratios, ROC/AUC y matriz de confusión."))]
    async fn model_logistic(&self, Parameters(a): Parameters<Analysis<models::LogisticParams>>, c: RequestContext<RoleServer>) -> CallToolResult {
        self.analyse("model_logistic", "models.logistic", a.dataset_id, a.seed, a.params, c.ct).await
    }

    #[tool(description = t!("Análisis de componentes principales."))]
    async fn model_pca(&self, Parameters(a): Parameters<Analysis<models::PcaParams>>, c: RequestContext<RoleServer>) -> CallToolResult {
        self.analyse("model_pca", "models.pca", a.dataset_id, a.seed, a.params, c.ct).await
    }

    #[tool(description = t!("Clustering K-Means++, jerárquico o DBSCAN."))]
    async fn model_cluster(&self, Parameters(a): Parameters<Analysis<models::ClusterParams>>, c: RequestContext<RoleServer>) -> CallToolResult {
        self.analyse("model_cluster", "models.cluster", a.dataset_id, a.seed, a.params, c.ct).await
    }

    #[tool(description = t!("Descompone una serie temporal en tendencia y estacionalidades, y detecta atípicos y cambios de nivel."))]
    async fn ts_decompose(&self, Parameters(a): Parameters<Analysis<series::DecomposeParams>>, c: RequestContext<RoleServer>) -> CallToolResult {
        self.analyse("ts_decompose", "models.decompose", a.dataset_id, a.seed, a.params, c.ct).await
    }

    #[tool(description = t!("Pronóstico con ARIMA/SARIMA/ARIMAX, ETS, MSTL, Holt-Winters, medias móviles o paseo aleatorio, comparación automática, bandas del 80 y 95 % y validación con datos reservados."))]
    async fn ts_forecast(&self, Parameters(a): Parameters<Analysis<series::ForecastParams>>, c: RequestContext<RoleServer>) -> CallToolResult {
        self.analyse("ts_forecast", "models.forecast", a.dataset_id, a.seed, a.params, c.ct).await
    }

    #[tool(description = t!("Volatilidad condicional GARCH(1,1) y su pronóstico."))]
    async fn ts_garch(&self, Parameters(a): Parameters<Analysis<series::GarchParams>>, c: RequestContext<RoleServer>) -> CallToolResult {
        self.analyse("ts_garch", "models.garch", a.dataset_id, a.seed, a.params, c.ct).await
    }

    #[tool(description = t!("Simulación de Monte Carlo: entradas con distribución, ecuaciones y resultados con percentiles, VaR/CVaR y sensibilidad. No necesita datos."))]
    async fn risk_run_montecarlo(&self, Parameters(a): Parameters<Analysis<RiskParams>>, c: RequestContext<RoleServer>) -> CallToolResult {
        self.analyse("risk_run_montecarlo", "risk.monte_carlo", None, a.seed, a.params, c.ct).await
    }

    #[tool(description = t!("Resuelve un modelo lineal o entero mixto escrito con restricciones legibles, con precios sombra y rangos de sensibilidad."))]
    async fn optim_solve_lp_milp(&self, Parameters(a): Parameters<Analysis<LinearParams>>, c: RequestContext<RoleServer>) -> CallToolResult {
        self.analyse("optim_solve_lp_milp", "optim.linear", a.dataset_id, a.seed, a.params, c.ct).await
    }

    #[tool(description = t!("Cartera de Markowitz con frontera eficiente a partir de rentabilidades o de medias y covarianzas."))]
    async fn optim_solve_portfolio_qp(&self, Parameters(a): Parameters<Analysis<PortfolioParams>>, c: RequestContext<RoleServer>) -> CallToolResult {
        self.analyse("optim_solve_portfolio_qp", "optim.portfolio", a.dataset_id, a.seed, a.params, c.ct).await
    }

    #[tool(description = t!("Resuelve el mismo modelo en varios escenarios, definidos a mano o enlazados a los percentiles de una simulación."))]
    async fn optim_run_scenarios(&self, Parameters(a): Parameters<Analysis<ScenarioParams>>, c: RequestContext<RoleServer>) -> CallToolResult {
        self.analyse("optim_run_scenarios", "optim.scenarios", a.dataset_id, a.seed, a.params, c.ct).await
    }

    #[tool(description = t!("Consulta por páginas las tablas de un resultado anterior."), annotations(read_only_hint = true))]
    async fn result_details(&self, Parameters(a): Parameters<DetailArgs>) -> CallToolResult {
        let args = json!({ "result_id": a.result_id, "table": a.table, "offset": a.offset, "limit": a.limit });
        self.call("result_details", args, move |e| details(&*e.result(&a.result_id)?, a.table.as_deref(), a.offset, a.limit)).await
    }

    #[tool(description = t!("Añade a la tabla de datos los residuos, los valores ajustados y otras columnas de una regresión o un ANOVA."))]
    async fn result_save_columns(&self, Parameters(a): Parameters<SaveColumnsArgs>) -> CallToolResult {
        self.call("result_save_columns", json!({ "result_id": a.result_id, "columns": a.columns }), move |e| {
            if a.columns.is_empty() {
                return Ok(json!({ "available": e.savable(&a.result_id)? }));
            }
            Ok(dataset_full(&e.save_columns(&a.result_id, &a.columns)?))
        })
        .await
    }

    #[tool(description = t!("Muestra un resultado en la ventana de StatAxis."))]
    async fn ui_focus_result(&self, Parameters(a): Parameters<ResultArgs>) -> CallToolResult {
        self.call("ui_focus_result", json!({ "result_id": a.result_id }), move |e| {
            e.focus(&a.result_id)?;
            let open = e.events().has_listeners();
            Ok(json!({ "result_id": a.result_id, "ui_synced": open, "message": if open { t!("Resultado visible en la aplicación.") } else { t!("La aplicación no está abierta.") } }))
        })
        .await
    }

    #[tool(description = t!("Exporta el informe del proyecto o los resultados indicados a Word (DOCX), HTML, Markdown, JSON o XLSX."))]
    async fn report_export(&self, Parameters(a): Parameters<ReportArgs>) -> CallToolResult {
        self.call("report_export", json!({ "path": a.path, "result_ids": a.result_ids }), move |e| {
            let format = match a.format {
                ReportFormat::Html => stataxis_report::Format::Html,
                ReportFormat::Markdown => stataxis_report::Format::Markdown,
                ReportFormat::Json => stataxis_report::Format::Json,
                ReportFormat::Xlsx => stataxis_report::Format::Xlsx,
                ReportFormat::Docx => stataxis_report::Format::Docx,
            };
            let path = e.access().write(&a.path)?;
            // Clients choose the content, so they must not choose the type of file.
            if path.extension().and_then(|x| x.to_str()).map(str::to_lowercase).as_deref() != Some(format.extension()) {
                return Err(StatError::invalid(tf!("El archivo debe terminar en .{}.", format.extension())));
            }
            if path.exists() && !a.overwrite {
                return Err(StatError::invalid(t!("El archivo ya existe. Usa overwrite=true para sustituirlo.")));
            }
            let d = e.document(&a.result_ids, a.title.as_deref())?;
            stataxis_report::export(&d, format, &path)?;
            Ok(json!({ "path": path.to_string_lossy(), "results": d.results().count() }))
        })
        .await
    }
}


#[prompt_router]
impl StatServer {
    fn user(&self, description: &str, text: String) -> GetPromptResult {
        GetPromptResult::new(vec![PromptMessage::new_text(Role::User, self.engine.say(text))]).with_description(self.engine.say(description))
    }

    #[prompt(name = "audit_dataset", description = t!("Audita la calidad de un conjunto de datos antes de analizarlo."))]
    async fn audit_dataset(&self, Parameters(a): Parameters<AuditArgs>) -> GetPromptResult {
        self.user(
            t!("Auditoría de calidad de datos"),
            tf!("Audita el conjunto de datos «{}» de StatAxis.\n\n1. Llama a dataset_profile y a dataset_sample (10 filas).\n2. Señala columnas con ausentes, constantes, identificadores, tipos mal detectados, atípicos (IQR y |z| > 3) y asimetrías fuertes.\n3. Si hay columnas numéricas relevantes, ejecuta stats_correlation para detectar redundancias.\n4. Propón una receta de limpieza con dataset_transform, explica cada paso y pide confirmación antes de aplicarla.\n5. Termina con una lista de riesgos para el análisis, ordenada por gravedad. Usa solo cifras devueltas por las herramientas.", a.dataset_id),
        )
    }

    #[prompt(name = "compare_groups_rigorously", description = t!("Compara una variable entre grupos comprobando los supuestos."))]
    async fn compare_groups_rigorously(&self, Parameters(a): Parameters<CompareArgs>) -> GetPromptResult {
        self.user(
            t!("Comparación rigurosa de grupos"),
            tf!("Compara «{}» entre los grupos de «{}» en el conjunto «{}».\n\n1. stats_describe con group=«{}».\n2. stats_normality con group=«{}».\n3. stats_hypothesis_test con test=auto. Si assumptions_warnings indica un supuesto incumplido, ejecuta la alternativa sugerida y compara ambas conclusiones.\n4. Informa del tamaño del efecto y de su intervalo, no solo del valor p, y de las comparaciones por pares si hay más de dos grupos.\n5. Explica qué se puede y qué no se puede concluir (causalidad, tamaño muestral, comparaciones múltiples).", a.value, a.group, a.dataset_id, a.group, a.group),
        )
    }

    #[prompt(name = "build_dcf_risk_model", description = t!("Construye un modelo de flujos descontados con riesgo."))]
    async fn build_dcf_risk_model(&self, Parameters(a): Parameters<DcfArgs>) -> GetPromptResult {
        self.user(
            t!("Modelo DCF con riesgo"),
            tf!("Construye un modelo de riesgo para este proyecto: {}\n\n1. Separa entradas inciertas (inversión, precios, volúmenes, costes, tasa) de las constantes. Usa PERT o triangular si solo hay mínimo, probable y máximo.\n2. Escribe las ecuaciones de los flujos anuales. Funciones disponibles: {}.\n3. Define como resultados van (threshold 0), tir (threshold = coste de capital) y payback (goal=lower).\n4. Añade correlaciones cuando dos entradas se muevan juntas.\n5. Ejecuta risk_run_montecarlo con 10.000 iteraciones y comenta P10/P50/P90, la probabilidad de superar el umbral, CVaR 95 % y las variables que más pesan.\n6. Indica qué supuestos has fijado tú para que se puedan revisar.", a.project, stataxis_risk::analysis::function_signatures().join(", ")),
        )
    }

    #[prompt(name = "formulate_optimization_problem", description = t!("Traduce un problema a un modelo de optimización y lo resuelve."))]
    async fn formulate_optimization_problem(&self, Parameters(a): Parameters<FormulateArgs>) -> GetPromptResult {
        self.user(
            t!("Formulación de un problema de optimización"),
            tf!("Formula y resuelve este problema: {}\n\n1. Define las variables de decisión con su tipo (continuous, integer, binary), unidades y cotas.\n2. Escribe el objetivo y las restricciones de forma legible, por ejemplo «2*mesas + 3*sillas <= madera», y pon las cifras que puedan cambiar en parameters.\n3. Muestra la formulación y resuélvela con optim_solve_lp_milp.\n4. Si es infactible, usa la tabla conflicts con result_details para explicar qué restricciones chocan. Si no está acotado, señala la que falta.\n5. Interpreta las restricciones activas y los precios sombra con sus rangos de validez.\n6. Si hay parámetros inciertos, compáralos con optim_run_scenarios.", a.problem),
        )
    }
}

const INSTRUCTIONS: &str = t!("Estación de trabajo estadística local. Carga datos con dataset_load, ejecuta análisis con las herramientas stats_*, model_*, ts_*, risk_* y optim_*, busca los demás en analysis_catalog para ejecutarlos con analysis_run, y consulta el detalle con result_details. Cada respuesta incluye métricas, avisos sobre supuestos e interpretación. Los datos no salen del equipo: solo se devuelven resúmenes y páginas de 100 filas como máximo.");

#[tool_handler(router = self.tool_router)]
#[prompt_handler(router = self.prompt_router)]
impl ServerHandler for StatServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().enable_resources().enable_prompts().build())
            .with_server_info(Implementation::new("stataxis", env!("CARGO_PKG_VERSION")))
            .with_instructions(self.engine.say(INSTRUCTIONS))
    }

    async fn list_tools(&self, _: Option<PaginatedRequestParams>, _: RequestContext<RoleServer>) -> std::result::Result<ListToolsResult, ErrorData> {
        let mut all = self.tool_router.list_all();
        for t in &mut all {
            t.description = t.description.take().map(|d| self.engine.say(d).into());
        }
        Ok(ListToolsResult::with_all_items(all))
    }

    async fn list_prompts(&self, _: Option<PaginatedRequestParams>, _: RequestContext<RoleServer>) -> std::result::Result<ListPromptsResult, ErrorData> {
        let mut all = self.prompt_router.list_all();
        for p in &mut all {
            p.description = p.description.take().map(|d| self.engine.say(d));
        }
        Ok(ListPromptsResult::with_all_items(all))
    }

    async fn list_resources(&self, _: Option<PaginatedRequestParams>, _: RequestContext<RoleServer>) -> std::result::Result<ListResourcesResult, ErrorData> {
        let item = |uri: String, name: String| Resource::new(uri, self.engine.say(name)).with_mime_type("application/json");
        let mut all = vec![
            item("stataxis://datasets".into(), t!("Conjuntos de datos").into()),
            item("stataxis://results".into(), t!("Resultados").into()),
            item("stataxis://workspace/state".into(), t!("Estado del proyecto").into()),
        ];
        for d in self.engine.datasets() {
            all.push(item(format!("stataxis://datasets/{}/schema", d.id), tf!("Esquema de {}", d.name)));
            all.push(item(format!("stataxis://datasets/{}/profile", d.id), tf!("Perfil de {}", d.name)));
        }
        all.extend(self.engine.results().into_iter().rev().take(50).map(|r| item(format!("stataxis://results/{}", r.id), r.title)));
        Ok(ListResourcesResult::with_all_items(all))
    }

    async fn list_resource_templates(&self, _: Option<PaginatedRequestParams>, _: RequestContext<RoleServer>) -> std::result::Result<ListResourceTemplatesResult, ErrorData> {
        let item = |uri: &str, name: &str| ResourceTemplate::new(uri, self.engine.say(name)).with_mime_type("application/json");
        Ok(ListResourceTemplatesResult::with_all_items(vec![
            item("stataxis://datasets/{id}/schema", t!("Esquema de un conjunto de datos")),
            item("stataxis://datasets/{id}/profile", t!("Perfil de un conjunto de datos")),
            item("stataxis://results/{id}{?table,offset,limit}", t!("Resultado de un análisis")),
        ]))
    }

    async fn read_resource(&self, request: ReadResourceRequestParams, _: RequestContext<RoleServer>) -> std::result::Result<ReadResourceResponse, ErrorData> {
        let (server, uri) = (self.clone(), request.uri.clone());
        let value = tokio::task::spawn_blocking(move || server.read(&uri))
            .await
            .map_err(|e| ErrorData::internal_error(e.to_string(), None))?
            .map_err(|e| ErrorData::resource_not_found(self.engine.say(e), Some(json!({ "uri": request.uri }))))?;
        let mut value = value;
        render_value(&mut value, self.engine.lang());
        let contents = ResourceContents::text(value.to_string(), request.uri).with_mime_type("application/json");
        Ok(ReadResourceResult::new(vec![contents]).into())
    }
}
