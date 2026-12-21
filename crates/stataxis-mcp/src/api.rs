//! Commands of the desktop interface, independent of any window toolkit.

use crate::engine::{Engine, ProjectState, RunRequest};
use crate::run::parse;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use stataxis_core::recipe::JoinSpec;
use stataxis_core::{DataSource, Origin, Result, StatError, TransformStep};
use stataxis_risk::input::InputDistribution;
use std::path::Path;
use tokio_util::sync::CancellationToken;

#[derive(Deserialize)]
struct Id {
    id: String,
}

#[derive(Deserialize)]
struct PathArg {
    path: String,
}

fn out(v: impl Serialize) -> Result<Value> {
    Ok(serde_json::to_value(v)?)
}

/// What the interface needs to know about a file before importing it.
fn inspect(path: &str) -> Result<Value> {
    let size = std::fs::metadata(path).map_err(|e| StatError::io(path, e))?.len();
    let extension = Path::new(path).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let mut v = json!({ "size": size, "type": Value::Null });
    match extension.as_str() {
        "csv" | "tsv" | "txt" | "tab" | "dat" => {
            use std::io::Read;
            let mut head = Vec::new();
            let file = std::fs::File::open(path).map_err(|e| StatError::io(path, e))?;
            file.take(65_536).read_to_end(&mut head).map_err(|e| StatError::io(path, e))?;
            let f = stataxis_io::load::sniff_csv(&head);
            v["type"] = "csv".into();
            v["delimiter"] = json!(char::from(f.delimiter));
            v["encoding"] = json!(f.encoding);
        }
        "parquet" | "pq" => v["type"] = "parquet".into(),
        "xlsx" | "xlsm" | "xls" | "xlsb" | "ods" => {
            v["type"] = "excel".into();
            v["sheets"] = json!(stataxis_io::excel::sheets(path)?);
        }
        "db" | "sqlite" | "sqlite3" | "db3" => {
            v["type"] = "sqlite".into();
            v["tables"] = json!(stataxis_io::sqlite::tables(path)?);
        }
        _ => return Err(StatError::invalid("Formato no admitido. Usa CSV, TSV, Parquet, Excel o SQLite.")),
    }
    Ok(v)
}

/// Runs a command; it blocks, so call it from a worker thread.
pub fn dispatch(engine: &Engine, command: &str, args: &Value) -> Result<Value> {
    match command {
        "catalog" => out(json!({
            "version": env!("CARGO_PKG_VERSION"),
            "samples": stataxis_io::datasets::SAMPLES,
            "optimization_templates": stataxis_optim::templates::all(),
            "risk_template": stataxis_risk::template::industrial_dcf(),
            "functions": stataxis_risk::analysis::function_signatures(),
        })),
        "workspace" => out(json!({ "datasets": engine.datasets(), "results": engine.results(), "project": engine.project(), "memory": engine.memory() })),
        "datasets" => out(engine.datasets()),
        "file_inspect" => inspect(&parse::<PathArg>(args)?.path),
        "dataset_load" => {
            #[derive(Deserialize)]
            struct A {
                source: DataSource,
                name: Option<String>,
            }
            let a: A = parse(args)?;
            out(engine.load(a.source, a.name, vec![])?)
        }
        "dataset_rows" => {
            #[derive(Deserialize)]
            struct A {
                id: String,
                offset: usize,
                limit: usize,
            }
            let a: A = parse(args)?;
            out(engine.rows(&a.id, a.offset, a.limit)?)
        }
        "dataset_profile" => out(engine.profile(&parse::<Id>(args)?.id)?.as_ref()),
        "dataset_recipe" => {
            #[derive(Deserialize)]
            struct A {
                id: String,
                recipe: Vec<TransformStep>,
            }
            let a: A = parse(args)?;
            out(engine.set_recipe(&a.id, a.recipe)?)
        }
        "dataset_source" => {
            #[derive(Deserialize)]
            struct A {
                id: String,
                source: DataSource,
            }
            let a: A = parse(args)?;
            out(engine.set_source(&a.id, a.source)?)
        }
        "dataset_rename" => {
            #[derive(Deserialize)]
            struct A {
                id: String,
                name: String,
            }
            let a: A = parse(args)?;
            engine.rename(&a.id, &a.name)?;
            Ok(Value::Null)
        }
        "dataset_unload" => {
            engine.unload(&parse::<Id>(args)?.id)?;
            Ok(Value::Null)
        }
        "join" | "join_preview" => {
            #[derive(Deserialize)]
            struct A {
                left: String,
                right: String,
                spec: JoinSpec,
                #[serde(default)]
                name: Option<String>,
            }
            let a: A = parse(args)?;
            if command == "join" {
                out(engine.join(&a.left, &a.right, a.spec, a.name)?)
            } else {
                out(engine.join_preview(&a.left, &a.right, &a.spec, 20)?)
            }
        }
        "scatter" => {
            #[derive(Deserialize)]
            struct A {
                id: String,
                x: String,
                y: String,
            }
            let a: A = parse(args)?;
            out(engine.scatter(&a.id, &a.x, &a.y)?)
        }
        "fit_input" => {
            #[derive(Deserialize)]
            struct A {
                id: String,
                column: String,
            }
            let a: A = parse(args)?;
            out(engine.fit_input(&a.id, &a.column)?)
        }
        "input_curve" => {
            #[derive(Deserialize)]
            struct A {
                distribution: InputDistribution,
            }
            out(parse::<A>(args)?.distribution.curve()?)
        }
        "model_import" => out(stataxis_optim::formats::import(&parse::<PathArg>(args)?.path)?),
        "run" => out(engine.run(parse::<RunRequest>(args)?, Origin::Gui, CancellationToken::new())?.as_ref()),
        "cancel" => out(engine.cancel(&parse::<Id>(args)?.id)),
        "result" => out(engine.result(&parse::<Id>(args)?.id)?.as_ref()),
        "result_remove" => {
            engine.remove_result(&parse::<Id>(args)?.id)?;
            Ok(Value::Null)
        }
        "memory" => out(engine.memory()),
        "memory_release" => out(engine.release_memory()),
        "project_set" => {
            engine.set_project(parse::<ProjectState>(args)?);
            Ok(Value::Null)
        }
        "project_new" => out(engine.new_project()),
        "project_open" => out(engine.open_project(Path::new(&parse::<PathArg>(args)?.path))?),
        "project_save" => {
            engine.save_project(Path::new(&parse::<PathArg>(args)?.path))?;
            Ok(Value::Null)
        }
        "report_html" => {
            let bytes = stataxis_report::render(&engine.document(&[], None)?, stataxis_report::Format::Html)?;
            out(String::from_utf8_lossy(&bytes))
        }
        "report_export" => {
            #[derive(Deserialize)]
            struct A {
                path: String,
                format: stataxis_report::Format,
                #[serde(default)]
                results: Vec<String>,
            }
            let a: A = parse(args)?;
            stataxis_report::export(&engine.document(&a.results, None)?, a.format, Path::new(&a.path))?;
            Ok(Value::Null)
        }
        _ => Err(StatError::Internal(format!("orden desconocida: {command}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_cover_a_working_session() {
        let e = Engine::new().unwrap();
        let call = |c: &str, a: Value| dispatch(&e, c, &a);
        let catalog = call("catalog", Value::Null).unwrap();
        assert_eq!((catalog["samples"].as_array().unwrap().len(), catalog["optimization_templates"].as_array().unwrap().len()), (5, 5));
        let d = call("dataset_load", json!({ "source": { "type": "sample", "name": "dcf_proyecto_industrial" } })).unwrap();
        let id = d["id"].clone();
        assert_eq!(call("dataset_rows", json!({ "id": id, "offset": 0, "limit": 3 })).unwrap().as_array().unwrap().len(), 3);
        assert!(call("dataset_profile", json!({ "id": id })).unwrap()[1]["bins"].is_array());
        assert!(call("fit_input", json!({ "id": id, "column": "precio_venta" })).unwrap()[0]["distribution"]["family"].is_string());
        assert!(call("input_curve", json!({ "distribution": { "family": "pert", "min": 0, "mode": 1, "max": 3 } })).unwrap()["x"].is_array());
        assert!(call("input_curve", json!({ "distribution": { "family": "normal", "mean": 0, "std": -1 } })).is_err());
        let r = call("run", json!({ "kind": "stats.describe", "params": { "columns": ["precio_venta"] }, "dataset_id": id })).unwrap();
        assert_eq!(call("result", json!({ "id": r["id"] })).unwrap()["title"], r["title"]);
        assert!(call("report_html", Value::Null).is_err());
        let block = json!({ "type": "result", "id": "b", "result_id": r["id"] });
        call("project_set", json!({ "name": "P", "seed": 1, "report": [block] })).unwrap();
        assert!(call("report_html", Value::Null).unwrap().as_str().unwrap().contains("<svg"));
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("d.csv");
        std::fs::write(&path, "a;b\n1;2\n").unwrap();
        assert_eq!(call("file_inspect", json!({ "path": path })).unwrap()["delimiter"], ";");
        assert!(call("file_inspect", json!({ "path": dir.path().join("x.exe") })).is_err());
        assert!(call("nada", Value::Null).is_err());
    }
}
