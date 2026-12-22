//! Streamable HTTP endpoint, reachable only from this machine.

use stataxis_core::{t, tf};
use crate::{server::StatServer, Engine};
use axum::extract::{Request, State};
use axum::http::{header, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::{routing::get, Json, Router};
use rmcp::transport::streamable_http_server::{session::local::LocalSessionManager, StreamableHttpServerConfig, StreamableHttpService};
use serde_json::json;
use stataxis_core::{Result, StatError};
use std::net::Ipv4Addr;
use std::sync::Arc;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

pub const MCP_PATH: &str = "/mcp";
/// Identifies this application to the stdio bridge.
pub const HEALTH_PATH: &str = "/health";

pub struct HttpServer {
    port: u16,
    stop: CancellationToken,
    task: JoinHandle<()>,
}

impl HttpServer {
    /// Binds to `127.0.0.1`; port 0 picks a free one.
    pub async fn start(engine: Engine, port: u16, token: Option<String>) -> Result<Self> {
        let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, port)).await.map_err(|e| {
            StatError::invalid(if e.kind() == std::io::ErrorKind::AddrInUse {
                tf!("El puerto {} está ocupado por otra aplicación. Elige otro en Ajustes.", port)
            } else {
                tf!("No se pudo abrir el puerto {}: {}", port, e)
            })
        })?;
        let port = listener.local_addr().map_err(|e| StatError::Internal(e.to_string()))?.port();
        let stop = CancellationToken::new();
        // Every request is self-contained; a browser page can never call it
        // because any request with an `Origin` header is rejected.
        let config = StreamableHttpServerConfig::default()
            .with_legacy_session_mode(false)
            .with_json_response(true)
            .enforce_origin_validation()
            .with_cancellation_token(stop.child_token());
        let service: StreamableHttpService<StatServer, LocalSessionManager> = StreamableHttpService::new(move || Ok(StatServer::new(engine.clone())), Default::default(), config);
        let token: Arc<Option<String>> = Arc::new(token.filter(|t| !t.is_empty()));
        let protected = Router::new().route_service(MCP_PATH, service).layer(middleware::from_fn_with_state(token.clone(), authorize));
        let secured = token.is_some();
        let app = protected.route(HEALTH_PATH, get(move || async move { Json(json!({ "app": "stataxis", "version": env!("CARGO_PKG_VERSION"), "auth": secured })) }));
        let signal = stop.clone();
        let task = tokio::spawn(async move {
            if let Err(e) = axum::serve(listener, app).with_graceful_shutdown(signal.cancelled_owned()).await {
                tracing::error!("local server stopped: {e}");
            }
        });
        Ok(Self { port, stop, task })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// Stops accepting calls and waits briefly for the ones in progress.
    pub async fn stop(self) {
        self.stop.cancel();
        let abort = self.task.abort_handle();
        if tokio::time::timeout(std::time::Duration::from_secs(2), self.task).await.is_err() {
            abort.abort();
        }
    }
}

/// Compares without revealing how many characters match.
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

async fn authorize(State(token): State<Arc<Option<String>>>, request: Request, next: Next) -> Response {
    if let Some(expected) = token.as_ref() {
        let given = request.headers().get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()).and_then(|v| v.split_once(' '));
        if !given.is_some_and(|(scheme, t)| scheme.eq_ignore_ascii_case("bearer") && same(t.trim().as_bytes(), expected.as_bytes())) {
            return (StatusCode::UNAUTHORIZED, [(header::WWW_AUTHENTICATE, "Bearer")], Json(json!({ "error": t!("Token de acceso ausente o incorrecto.") }))).into_response();
        }
    }
    next.run(request).await
}
