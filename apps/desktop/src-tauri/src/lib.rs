//! Window of StatAxis. Every calculation lives in the engine crates.

mod settings;

use serde::Serialize;
use serde_json::Value;
use settings::Settings;
use stataxis_core::{AppEvent, StatError};
use stataxis_mcp::{access::AccessPolicy, api, http::HttpServer, limit_data_threads, Engine};
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::sync::broadcast::error::RecvError;

type Reply<T> = Result<T, StatError>;

struct App {
    engine: Engine,
    settings: Mutex<Settings>,
    settings_path: PathBuf,
    server: tokio::sync::Mutex<Option<HttpServer>>,
}

#[derive(Debug, Clone, Serialize)]
struct McpStatus {
    running: bool,
    port: u16,
    error: Option<String>,
    /// Executable for clients that talk over standard input and output.
    bridge: String,
}

impl App {
    fn settings(&self) -> Settings {
        self.settings.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn configure(&self, s: &Settings) -> Reply<()> {
        self.engine.set_threads(s.threads)?;
        self.engine.set_budget(s.memory_mb << 20);
        self.engine.set_access(AccessPolicy { folders: s.mcp_folders.clone() });
        Ok(())
    }

    /// Restarts the local server with the current preferences.
    async fn restart(&self) -> McpStatus {
        let s = self.settings();
        let mut slot = self.server.lock().await;
        if let Some(old) = slot.take() {
            old.stop().await;
        }
        let mut error = None;
        if s.mcp_enabled {
            match HttpServer::start(self.engine.clone(), s.mcp_port, Some(s.mcp_token)).await {
                Ok(server) => *slot = Some(server),
                Err(e) => {
                    self.engine.log("error", e.to_string());
                    error = Some(e.to_string());
                }
            }
        }
        status(slot.as_ref(), s.mcp_port, error)
    }
}

fn status(server: Option<&HttpServer>, port: u16, error: Option<String>) -> McpStatus {
    let name = if cfg!(windows) { "stataxis-mcp.exe" } else { "stataxis-mcp" };
    let bridge = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.join(name))).map_or_else(|| name.into(), |p| p.to_string_lossy().into_owned());
    McpStatus { running: server.is_some(), port: server.map_or(port, HttpServer::port), error, bridge }
}

/// Runs an engine command away from the interface thread.
#[tauri::command]
async fn engine(app: State<'_, App>, command: String, args: Value) -> Reply<Value> {
    let engine = app.engine.clone();
    tauri::async_runtime::spawn_blocking(move || api::dispatch(&engine, &command, &args)).await.map_err(|e| StatError::Internal(e.to_string()))?
}

#[tauri::command]
fn settings_get(app: State<'_, App>) -> Settings {
    app.settings()
}

#[tauri::command]
async fn settings_set(app: State<'_, App>, settings: Settings) -> Reply<McpStatus> {
    settings.validate()?;
    let old = app.settings();
    settings.save(&app.settings_path)?;
    app.configure(&settings)?;
    let restart = (old.mcp_enabled, old.mcp_port, &old.mcp_token) != (settings.mcp_enabled, settings.mcp_port, &settings.mcp_token);
    *app.settings.lock().unwrap_or_else(PoisonError::into_inner) = settings;
    if restart {
        return Ok(app.restart().await);
    }
    mcp_status(app).await
}

#[tauri::command]
async fn mcp_status(app: State<'_, App>) -> Reply<McpStatus> {
    let port = app.settings().mcp_port;
    Ok(status(app.server.lock().await.as_ref(), port, None))
}

/// Project given on the command line by a double click on its file.
#[tauri::command]
fn startup_file() -> Option<String> {
    std::env::args().nth(1).filter(|a| a.to_lowercase().ends_with(".stataxis"))
}

fn forward_events(handle: AppHandle, engine: &Engine) {
    let mut events = engine.events().subscribe();
    tauri::async_runtime::spawn(async move {
        loop {
            match events.recv().await {
                Ok(e) => {
                    let name = if matches!(e, AppEvent::McpCall { .. }) { "mcp:event" } else { "engine:event" };
                    if let Err(e) = handle.emit(name, &e) {
                        tracing::warn!("event not delivered: {e}");
                    }
                }
                Err(RecvError::Lagged(n)) => tracing::warn!("{n} events skipped"),
                Err(RecvError::Closed) => break,
            }
        }
    });
}

pub fn run() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "warn".into()))
        .init();
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let settings_path = app.path().app_config_dir()?.join("settings.json");
            let settings = Settings::load(&settings_path);
            limit_data_threads(settings.threads);
            let state = App { engine: Engine::with_limits(settings.memory_mb << 20, settings.threads)?, settings: Mutex::new(settings.clone()), settings_path, server: Default::default() };
            state.configure(&settings)?;
            forward_events(app.handle().clone(), &state.engine);
            app.manage(state);
            let handle = app.handle().clone();
            tauri::async_runtime::block_on(async move { handle.state::<App>().restart().await });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![engine, settings_get, settings_set, mcp_status, startup_file])
        .run(tauri::generate_context!())?;
    Ok(())
}
