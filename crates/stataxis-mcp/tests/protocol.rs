//! End-to-end checks of the MCP server and the stdio bridge with a real client.

use rmcp::model::{CallToolRequestParams, GetPromptRequestParams, ReadResourceRequestParams, ResourceContents};
use rmcp::service::RunningService;
use rmcp::transport::streamable_http_client::StreamableHttpClientTransportConfig;
use rmcp::transport::StreamableHttpClientTransport;
use rmcp::{RoleClient, ServiceExt};
use serde_json::{json, Value};
use stataxis_core::AppEvent;
use stataxis_mcp::access::AccessPolicy;
use stataxis_mcp::bridge::{application_is_open, Bridge};
use stataxis_mcp::{http::HttpServer, Engine};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

type Client = RunningService<RoleClient, ()>;

async fn http_client(port: u16, token: Option<&str>) -> Result<Client, String> {
    let mut config = StreamableHttpClientTransportConfig::with_uri(format!("http://127.0.0.1:{port}/mcp"));
    if let Some(t) = token {
        config = config.auth_header(t);
    }
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    ().serve(StreamableHttpClientTransport::with_client(client, config)).await.map_err(|e| e.to_string())
}

async fn bridge_client(bridge: Bridge) -> Client {
    let (a, b) = tokio::io::duplex(1 << 16);
    tokio::spawn(async move {
        let service = bridge.serve(b).await.unwrap();
        let _ = service.waiting().await;
    });
    ().serve(a).await.unwrap()
}

/// Returns the structured answer and whether it was an error.
async fn call(c: &Client, tool: &'static str, args: Value) -> (Value, bool) {
    let r = c.call_tool(CallToolRequestParams::new(tool).with_arguments(args.as_object().unwrap().clone())).await.unwrap();
    (r.structured_content.unwrap(), r.is_error == Some(true))
}

async fn ok(c: &Client, tool: &'static str, args: Value) -> Value {
    let (v, failed) = call(c, tool, args).await;
    assert!(!failed, "{tool}: {v}");
    v
}

async fn read(c: &Client, uri: &str) -> Value {
    let r = c.read_resource(ReadResourceRequestParams::new(uri)).await.unwrap();
    match &r.contents[0] {
        ResourceContents::TextResourceContents { text, .. } => serde_json::from_str(text).unwrap(),
        other => panic!("{other:?}"),
    }
}

async fn raw(port: u16, request: String) -> String {
    let mut s = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    s.write_all(request.as_bytes()).await.unwrap();
    let mut out = String::new();
    s.read_to_string(&mut out).await.unwrap();
    out
}

const TOOLS: [&str; 32] = [
    "analysis_catalog", "analysis_run", "dataset_join", "dataset_load", "dataset_profile", "dataset_sample", "dataset_transform", "dataset_unload", "design_create", "model_cluster", "model_logistic",
    "model_pca", "model_regression", "optim_run_scenarios", "optim_solve_lp_milp", "optim_solve_portfolio_qp", "report_export", "result_details", "result_save_columns",
    "risk_run_montecarlo", "stats_correlation", "stats_describe", "stats_fit_distribution", "stats_hypothesis_test", "stats_normality",
    "table_create", "table_edit", "table_reshape", "ts_decompose", "ts_forecast", "ts_garch", "ui_focus_result",
];

#[tokio::test(flavor = "multi_thread")]
async fn full_session_over_http() {
    let engine = Engine::new().unwrap();
    let mut events = engine.events().subscribe();
    let server = HttpServer::start(engine.clone(), 0, None).await.unwrap();
    let c = http_client(server.port(), None).await.unwrap();

    let tools = c.list_all_tools().await.unwrap();
    let mut names: Vec<&str> = tools.iter().map(|t| t.name.as_ref()).collect();
    names.sort_unstable();
    assert_eq!(names, TOOLS);
    for t in &tools {
        let schema = serde_json::to_string(&t.input_schema).unwrap();
        assert!(schema.contains("\"properties\""), "{}: {schema}", t.name);
    }
    let regression = tools.iter().find(|t| t.name == "model_regression").unwrap();
    let p = &regression.input_schema["properties"];
    assert!(p.get("dataset_id").is_some() && p.get("formula").is_some());

    let d = ok(&c, "dataset_load", json!({ "source": { "type": "sample", "name": "ensayo_clinico_ab" } })).await;
    let id = d["dataset_id"].as_str().unwrap().to_string();
    let s = ok(&c, "dataset_sample", json!({ "dataset_id": id, "limit": 5_000 })).await;
    assert_eq!(s["rows"].as_array().unwrap().len(), 100);
    let p = ok(&c, "dataset_profile", json!({ "dataset_id": id })).await;
    assert!(p["columns"].as_array().unwrap().iter().any(|c| c["name"] == "biomarcador" && c["numeric"]["mean"].is_number()));
    let (value, group) = ("biomarcador", "grupo");

    // Tables can be written from nothing and changed.
    let t = ok(&c, "table_create", json!({ "name": "notas", "columns": ["x", "g"], "rows": [[1, "a"], [2.5, "b"]] })).await;
    assert_eq!((&t["rows"], &t["columns"][0]["kind"]), (&json!(2), &json!("number")));
    let t = ok(&c, "table_edit", json!({ "dataset_id": "notas", "edits": [{ "op": "write", "row": 2, "column": 0, "cells": [[4, "c"]] }, { "op": "rename_column", "from": "g", "to": "grupo" }] })).await;
    assert_eq!((&t["rows"], &t["columns"][1]["name"]), (&json!(3), &json!("grupo")));
    ok(&c, "dataset_unload", json!({ "dataset_id": "notas" })).await;

    // Answers are compact and mention the interface that is listening.
    let r = ok(&c, "stats_hypothesis_test", json!({ "test": "t_student", "value": value, "group": group })).await;
    for k in ["result_id", "summary_metrics", "assumptions_warnings", "interpretation_facts"] {
        assert!(r.get(k).is_some(), "{k}");
    }
    assert_eq!(r["ui_synced"], true);
    assert!(!r["assumptions_warnings"].as_array().unwrap().is_empty());
    assert!(r.to_string().len() < 20_000);
    let result = r["result_id"].as_str().unwrap().to_string();
    let table = r["tables"][0]["id"].as_str().unwrap().to_string();
    let t = ok(&c, "result_details", json!({ "result_id": result, "table": table, "limit": 1 })).await;
    assert_eq!(t["rows"].as_array().unwrap().len(), 1);

    let mut seen = Vec::new();
    while let Ok(e) = events.try_recv() {
        if let AppEvent::McpCall { tool, ok, .. } = e {
            assert!(ok);
            seen.push(tool);
        }
    }
    assert_eq!(seen, ["dataset_load", "dataset_sample", "dataset_profile", "table_create", "table_edit", "dataset_unload", "stats_hypothesis_test", "result_details"]);
    ok(&c, "ui_focus_result", json!({ "result_id": result })).await;
    assert!(matches!(events.try_recv(), Ok(AppEvent::FocusResult { result_id }) if result_id == result));

    // Resources
    assert_eq!(read(&c, "stataxis://datasets").await["datasets"].as_array().unwrap().len(), 1);
    assert!(read(&c, &format!("stataxis://datasets/{id}/schema")).await["columns"].as_array().unwrap().len() > 2);
    assert!(read(&c, &format!("stataxis://datasets/{id}/profile")).await["columns"].is_array());
    assert_eq!(read(&c, "stataxis://results").await["results"][0]["id"], result.as_str());
    assert_eq!(read(&c, &format!("stataxis://results/{result}?table={table}&limit=1")).await["rows"].as_array().unwrap().len(), 1);
    assert_eq!(read(&c, "stataxis://workspace/state").await["interface_open"], true);
    assert!(c.read_resource(ReadResourceRequestParams::new("stataxis://nada")).await.is_err());
    assert_eq!(c.list_all_resource_templates().await.unwrap().len(), 3);

    // Prompts
    assert_eq!(c.list_all_prompts().await.unwrap().len(), 4);
    let args = json!({ "project": "una planta" }).as_object().unwrap().clone();
    let prompt = c.get_prompt(GetPromptRequestParams::new("build_dcf_risk_model").with_arguments(args)).await.unwrap();
    assert!(serde_json::to_string(&prompt).unwrap().contains("npv"));

    // Errors are explained instead of breaking the protocol.
    let (e, failed) = call(&c, "model_regression", json!({ "formula": "nada ~ x" })).await;
    assert!(failed && e["error"]["message"].is_string());
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn every_analysis_tool_works() {
    let engine = Engine::new().unwrap();
    let server = HttpServer::start(engine.clone(), 0, None).await.unwrap();
    let c = http_client(server.port(), None).await.unwrap();
    let load = |name: &'static str| {
        let c = &c;
        async move { ok(c, "dataset_load", json!({ "source": { "type": "sample", "name": name } })).await["dataset_id"].as_str().unwrap().to_string() }
    };
    let (retail, demand, assets) = (load("ventas_retail").await, load("demanda_estacional").await, load("activos_cartera").await);
    let columns = |id: &str, kind: &str| -> Vec<String> {
        engine.dataset(id).unwrap().columns.iter().filter(|c| serde_json::to_value(c.kind).unwrap() == kind).map(|c| c.name.clone()).collect()
    };
    let (num, text, returns, series) = (columns(&retail, "number"), columns(&retail, "text"), columns(&assets, "number"), columns(&demand, "number"));
    let formula = format!("{} ~ {} + C({})", num[0], num[1], text[0]);
    ok(&c, "stats_describe", json!({ "dataset_id": retail, "columns": num, "group": text[0] })).await;
    ok(&c, "stats_normality", json!({ "dataset_id": retail, "column": num[0] })).await;
    ok(&c, "stats_fit_distribution", json!({ "dataset_id": retail, "column": num[0] })).await;
    ok(&c, "stats_correlation", json!({ "dataset_id": retail, "columns": num })).await;
    ok(&c, "model_regression", json!({ "dataset_id": retail, "formula": formula, "hc3": true })).await;
    ok(&c, "model_pca", json!({ "dataset_id": retail, "columns": num })).await;
    ok(&c, "model_cluster", json!({ "dataset_id": retail, "columns": num, "k": 3 })).await;
    ok(&c, "ts_decompose", json!({ "dataset_id": demand, "value": series[0], "periods": [7] })).await;
    ok(&c, "ts_forecast", json!({ "dataset_id": demand, "value": series[0], "method": "mstl_ets", "periods": [7], "horizon": 14 })).await;
    ok(&c, "ts_garch", json!({ "dataset_id": assets, "value": returns[0] })).await;
    ok(&c, "optim_solve_portfolio_qp", json!({ "dataset_id": assets, "assets": returns, "max_weight": 0.4 })).await;
    let trial = load("ensayo_clinico_ab").await;
    let (tn, tt) = (columns(&trial, "number"), columns(&trial, "text"));
    let binary = tt.iter().find(|c| engine.profile(&trial).unwrap().iter().any(|p| p.name == **c && p.distinct == 2)).unwrap();
    ok(&c, "model_logistic", json!({ "dataset_id": trial, "formula": format!("{binary} ~ {}", tn[0]) })).await;

    let mut risk = serde_json::to_value(stataxis_risk::template::industrial_dcf()).unwrap();
    risk["iterations"] = json!(2_000);
    risk["seed"] = json!(11);
    let r = ok(&c, "risk_run_montecarlo", risk).await;
    assert_eq!(r["seed"], 11);
    let model = json!({
        "sense": "maximize", "objective": "margen*x + 2*y", "variables": [{ "name": "x" }, { "name": "y", "kind": "integer" }],
        "constraints": [{ "name": "horas", "expression": "x + y <= 10" }], "parameters": { "margen": 3 }
    });
    ok(&c, "optim_solve_lp_milp", model.clone()).await;
    ok(&c, "optim_run_scenarios", json!({ "model": model, "simulation": { "result_id": r["result_id"], "links": [{ "parameter": "margen", "variable": "precio_venta" }] } })).await;
    let j = ok(&c, "dataset_join", json!({ "left": retail, "right": retail, "kind": "inner", "left_on": [text[0]], "preview": true })).await;
    assert!(j["result_rows"].as_u64() > Some(0));
    ok(&c, "dataset_transform", json!({ "dataset_id": retail, "steps": [{ "op": "derive", "name": "doble", "expression": format!("{} * 2", num[0]) }] })).await;
    ok(&c, "dataset_unload", json!({ "dataset_id": retail })).await;
    server.stop().await;
}

/// The catalogue covers every analysis and what it says is enough to run them.
#[tokio::test(flavor = "multi_thread")]
async fn the_catalogue_leads_to_every_analysis() {
    let engine = Engine::new().unwrap();
    let server = HttpServer::start(engine.clone(), 0, None).await.unwrap();
    let c = http_client(server.port(), None).await.unwrap();
    let list = ok(&c, "analysis_catalog", json!({})).await;
    assert!(list.to_string().len() < 6_000, "{}", list.to_string().len());
    let kinds: Vec<&str> = list["analyses"].as_array().unwrap().iter().map(|a| a[0].as_str().unwrap()).collect();
    assert_eq!(kinds, stataxis_mcp::run::KINDS.iter().map(|k| k.0).collect::<Vec<_>>());
    for kind in &kinds {
        let e = ok(&c, "analysis_catalog", json!({ "kind": kind })).await;
        assert!(e["params_schema"]["properties"].as_object().is_some_and(|p| !p.is_empty()), "{e}");
        assert!(!e.to_string().contains("$schema") && e.to_string().len() < 20_000, "{kind}: {}", e.to_string().len());
    }
    // A parameter called "title" survives the cleaning.
    assert!(ok(&c, "analysis_catalog", json!({ "kind": "business.chart" })).await["params_schema"]["properties"].get("title").is_some());
    let found = ok(&c, "analysis_catalog", json!({ "search": "Granger" })).await;
    // Its own test and the one of Engle and Granger.
    assert_eq!(found["analyses"].as_array().unwrap().len(), 2);
    assert!(call(&c, "analysis_catalog", json!({ "kind": "nada" })).await.1);

    let load = |name: &'static str| {
        let c = &c;
        async move { ok(c, "dataset_load", json!({ "source": { "type": "sample", "name": name } })).await["dataset_id"].as_str().unwrap().to_string() }
    };
    let run = |kind: &'static str, id: Option<String>, params: Value| {
        let c = &c;
        async move {
            let r = ok(c, "analysis_run", json!({ "kind": kind, "dataset_id": id, "params": params })).await;
            assert!(!r["interpretation_facts"].as_array().unwrap().is_empty() && r.to_string().len() < 20_000, "{kind}: {r}");
            r
        }
    };
    let metric = |r: &Value, key: &str| r["summary_metrics"].as_array().unwrap().iter().find(|m| m["key"] == key).unwrap()["value"].as_f64().unwrap();
    let (shafts, economy, bearings) = (load("proceso_ejes").await, load("economia_trimestral").await, load("vida_rodamientos").await);
    // Without data: the classic two-sample size and the margin of a survey.
    assert_eq!(metric(&run("stats.power", None, json!({ "difference": 5, "sd": 10 })).await, "n"), 64.0);
    assert_eq!(metric(&run("stats.precision", None, json!({ "estimate": "proportion" })).await, "n"), 385.0);
    run("quality.acceptance", None, json!({})).await;
    let names = |id: &str| engine.dataset(id).unwrap().columns.iter().map(|c| c.name.clone()).collect::<Vec<_>>();
    let measure = names(&shafts).into_iter().find(|n| n == "diametro").unwrap();
    run("quality.control", Some(shafts.clone()), json!({ "columns": [measure], "size": 5 })).await;
    run("models.granger", Some(economy.clone()), json!({ "time": "fecha", "columns": ["pib", "consumo"], "change": "diff" })).await;
    run("models.cointegration", Some(economy.clone()), json!({ "time": "fecha", "columns": ["consumo", "pib"] })).await;
    run("models.smoothing", Some(economy.clone()), json!({ "time": "fecha", "value": "pib", "method": "centred", "window": 5 })).await;
    let life = names(&bearings);
    run("quality.life", Some(bearings.clone()), json!({ "time": life.iter().find(|n| n.contains("horas")).unwrap() })).await;
    // Only some rows, and the residuals back in the table.
    let r = ok(&c, "analysis_run", json!({ "kind": "models.regression", "dataset_id": economy, "params": { "formula": "consumo ~ pib" }, "filter": "pib > 500" })).await;
    let available = ok(&c, "result_save_columns", json!({ "result_id": r["result_id"] })).await;
    assert_eq!(available["available"][0][0], "residuals");
    let t = ok(&c, "result_save_columns", json!({ "result_id": r["result_id"], "columns": ["residuals"] })).await;
    assert_eq!(t["columns"].as_array().unwrap().len(), names(&economy).len());
    assert!(t["columns"].as_array().unwrap().iter().any(|c| c["name"].as_str().unwrap().contains("RES")));

    // A design: look, create, write the answers and analyse them.
    let design = json!({ "factors": [{ "name": "temp", "levels": ["150", "180"] }, { "name": "tiempo", "levels": ["10", "20"] }], "layout": { "type": "factorial" }, "replicates": 2, "response": "y", "seed": 3, "name": "ensayo" });
    let mut look = design.clone();
    look["preview"] = json!(true);
    let before = engine.datasets().len();
    assert_eq!(ok(&c, "design_create", look).await["runs"], 8);
    assert_eq!(engine.datasets().len(), before);
    let d = ok(&c, "design_create", design).await;
    assert_eq!((&d["rows"], &d["name"]), (&json!(8), &json!("ensayo")));
    let y = d["columns"].as_array().unwrap().iter().position(|c| c["name"] == "y").unwrap();
    let cells: Vec<Value> = [61, 70, 64, 77, 60, 71, 66, 75].iter().map(|v| json!([v])).collect();
    ok(&c, "table_edit", json!({ "dataset_id": "ensayo", "edits": [{ "op": "write", "row": 0, "column": y, "cells": cells }] })).await;
    run("models.anova", Some("ensayo".into()), json!({ "response": "y", "factors": ["temp", "tiempo"] })).await;
    let t = ok(&c, "table_reshape", json!({ "dataset_id": "ensayo", "how": { "op": "copy", "condition": "y > 65" }, "name": "altas" })).await;
    assert_eq!((&t["name"], &t["rows"]), (&json!("altas"), &json!(5)));

    // Mistakes are explained.
    let (e, failed) = call(&c, "analysis_run", json!({ "kind": "nada" })).await;
    assert!(failed && e["error"]["message"].as_str().unwrap().contains("nada"));
    assert!(call(&c, "analysis_run", json!({ "kind": "models.var", "dataset_id": "ensayo", "params": { "columns": "y" } })).await.1);
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn files_respect_the_allowed_folders() {
    let (allowed, other) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    for d in [&allowed, &other] {
        std::fs::write(d.path().join("a.csv"), "x;y\n1;2\n3;4\n5;6\n").unwrap();
    }
    let engine = Engine::new().unwrap();
    engine.set_access(AccessPolicy { folders: vec![allowed.path().into()] });
    let server = HttpServer::start(engine, 0, None).await.unwrap();
    let c = http_client(server.port(), None).await.unwrap();
    let source = |d: &tempfile::TempDir| json!({ "source": { "type": "csv", "path": d.path().join("a.csv") } });
    let (e, failed) = call(&c, "dataset_load", source(&other)).await;
    assert!(failed && e["error"]["code"] == "permission_denied");
    ok(&c, "dataset_load", source(&allowed)).await;
    let r = ok(&c, "stats_describe", json!({ "columns": ["x"] })).await;
    let export = |path: std::path::PathBuf, overwrite: bool| json!({ "format": "html", "path": path, "result_ids": [r["result_id"]], "overwrite": overwrite });
    let target = allowed.path().join("informe.html");
    ok(&c, "report_export", export(target.clone(), false)).await;
    assert!(std::fs::read_to_string(&target).unwrap().contains("<svg"));
    assert!(call(&c, "report_export", export(target.clone(), false)).await.1);
    ok(&c, "report_export", export(target, true)).await;
    assert!(call(&c, "report_export", export(allowed.path().join("informe.bat"), false)).await.1);
    assert!(call(&c, "report_export", export(other.path().join("informe.html"), false)).await.1);
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn local_only_with_token_and_without_browsers() {
    let server = HttpServer::start(Engine::new().unwrap(), 0, Some("secreto".into())).await.unwrap();
    let port = server.port();
    assert!(http_client(port, None).await.is_err());
    assert!(http_client(port, Some("otro")).await.is_err());
    assert_eq!(http_client(port, Some("secreto")).await.unwrap().list_all_tools().await.unwrap().len(), TOOLS.len());
    let body = r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#;
    let post = |extra: &str, host: &str| {
        format!("POST /mcp HTTP/1.1\r\nHost: {host}\r\nAuthorization: Bearer secreto\r\nContent-Type: application/json\r\nAccept: application/json, text/event-stream\r\n{extra}Connection: close\r\nContent-Length: {}\r\n\r\n{body}", body.len())
    };
    let host = format!("127.0.0.1:{port}");
    assert!(raw(port, post("", &host)).await.starts_with("HTTP/1.1 200"));
    assert!(raw(port, post("Origin: https://example.com\r\n", &host)).await.starts_with("HTTP/1.1 403"));
    assert!(raw(port, post("", "example.com")).await.starts_with("HTTP/1.1 403"));
    // The port is taken and the message says what to do.
    let e = HttpServer::start(Engine::new().unwrap(), port, None).await.err().unwrap();
    assert!(e.to_string().contains("Ajustes"));
    assert!(application_is_open(port).await);
    server.stop().await;
    assert!(!application_is_open(port).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn bridge_uses_the_open_application_and_survives_its_closing() {
    let gui = Engine::new().unwrap();
    let server = HttpServer::start(gui.clone(), 0, Some("t".into())).await.unwrap();
    let port = server.port();
    let c = bridge_client(Bridge::new(Engine::new().unwrap(), port, Some("t".into()), false)).await;
    assert_eq!(c.list_all_tools().await.unwrap().len(), TOOLS.len());
    ok(&c, "dataset_load", json!({ "source": { "type": "sample", "name": "ventas_retail" } })).await;
    assert_eq!(gui.datasets().len(), 1);
    assert_eq!(read(&c, "stataxis://datasets").await["datasets"].as_array().unwrap().len(), 1);
    server.stop().await;
    let mut answers = vec![];
    for _ in 0..2 {
        answers.push(call(&c, "dataset_load", json!({ "source": { "type": "sample", "name": "activos_cartera" } })).await.1);
    }
    // One call may report the lost connection; the next one works alone.
    assert!(!answers[1]);
    assert_eq!(gui.datasets().len(), 1);

    let wrong = HttpServer::start(gui, 0, Some("otro".into())).await.unwrap();
    let c = bridge_client(Bridge::new(Engine::new().unwrap(), wrong.port(), None, false)).await;
    let (e, failed) = call(&c, "dataset_sample", json!({ "dataset_id": "x" })).await;
    assert!(failed && e["error"]["message"].as_str().unwrap().contains("token"));
    wrong.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn binary_speaks_the_protocol_over_stdio() {
    let mut child = tokio::process::Command::new(env!("CARGO_BIN_EXE_stataxis-mcp"))
        .arg("--headless")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let c = ().serve((child.stdout.take().unwrap(), child.stdin.take().unwrap())).await.unwrap();
    let info = c.peer_info().unwrap();
    assert!(serde_json::to_string(&*info).unwrap().contains("stataxis"));
    ok(&c, "dataset_load", json!({ "source": { "type": "sample", "name": "ventas_retail" } })).await;
    assert_eq!(read(&c, "stataxis://workspace/state").await["interface_open"], false);
    c.cancel().await.unwrap();
    let status = tokio::time::timeout(std::time::Duration::from_secs(10), child.wait()).await.unwrap().unwrap();
    assert!(status.success());
}
