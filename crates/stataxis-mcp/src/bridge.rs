//! Stdio bridge. Forwards every call to the open application so that results
//! appear live, and falls back to an engine of its own when it is closed.

use stataxis_core::t;
use crate::http::{HEALTH_PATH, MCP_PATH};
use crate::{server::StatServer, Engine};
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, GetPromptRequestParams, GetPromptResponse, ListPromptsResult, ListResourceTemplatesResult,
    ListResourcesResult, ListToolsResult, PaginatedRequestParams, ReadResourceRequestParams, ReadResourceResponse, ServerConfig,
};
use rmcp::service::{Peer, RequestContext, RunningService, ServiceError};
use rmcp::transport::streamable_http_client::StreamableHttpClientTransportConfig;
use rmcp::transport::StreamableHttpClientTransport;
use rmcp::{ErrorData, RoleClient, RoleServer, ServerHandler, ServiceExt};
use serde_json::json;
use std::net::Ipv4Addr;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::Mutex;

pub struct Bridge {
    port: u16,
    token: Option<String>,
    engine: Engine,
    local: StatServer,
    /// Forces the engine of this process even if the application is open.
    headless: bool,
    remote: Arc<Mutex<Option<RunningService<RoleClient, ()>>>>,
}

/// Whether StatAxis, and not another program, is listening on the port.
pub async fn application_is_open(port: u16) -> bool {
    let probe = async {
        let mut s = tokio::net::TcpStream::connect((Ipv4Addr::LOCALHOST, port)).await.ok()?;
        let request = format!("GET {HEALTH_PATH} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n");
        s.write_all(request.as_bytes()).await.ok()?;
        let mut answer = Vec::new();
        s.take(4_096).read_to_end(&mut answer).await.ok()?;
        let text = String::from_utf8_lossy(&answer).into_owned();
        (text.starts_with("HTTP/1.1 200") && text.contains("\"app\":\"stataxis\"")).then_some(())
    };
    matches!(tokio::time::timeout(Duration::from_millis(800), probe).await, Ok(Some(())))
}

impl Bridge {
    pub fn new(engine: Engine, port: u16, token: Option<String>, headless: bool) -> Self {
        Self { port, token, local: StatServer::new(engine.clone()), engine, headless, remote: Arc::default() }
    }

    /// Connection with the application, or `None` to work here. Once this
    /// process holds data it keeps using it, so identifiers stay valid.
    async fn remote(&self) -> Result<Option<Peer<RoleClient>>, ErrorData> {
        if self.headless {
            return Ok(None);
        }
        let mut slot = self.remote.lock().await;
        if let Some(r) = slot.as_ref() {
            if !r.is_closed() {
                return Ok(Some(r.peer().clone()));
            }
            *slot = None;
        }
        let busy = !self.engine.datasets().is_empty() || !self.engine.results().is_empty();
        if busy || !application_is_open(self.port).await {
            return Ok(None);
        }
        let mut config = StreamableHttpClientTransportConfig::with_uri(format!("http://127.0.0.1:{}{MCP_PATH}", self.port));
        if let Some(t) = &self.token {
            config = config.auth_header(t.clone());
        }
        // Loopback traffic must never go through a system proxy.
        let client = reqwest::Client::builder().no_proxy().pool_max_idle_per_host(0).build().map_err(|e| ErrorData::internal_error(e.to_string(), None))?;
        let service = ().serve(StreamableHttpClientTransport::with_client(client, config)).await.map_err(|e| {
            tracing::warn!("cannot connect to the application: {e}");
            ErrorData::internal_error(self.engine.say(t!("StatAxis está abierto pero ha rechazado la conexión. Comprueba el token de acceso (--token o STATAXIS_MCP_TOKEN).")), None)
        })?;
        let peer = service.peer().clone();
        *slot = Some(service);
        Ok(Some(peer))
    }

    /// Protocol errors are passed on; anything else means the application is gone.
    async fn failure(&self, e: ServiceError) -> ErrorData {
        if let ServiceError::McpError(e) = e {
            return e;
        }
        tracing::warn!("connection lost: {e}");
        if let Some(r) = self.remote.lock().await.take() {
            let _ = r.cancel().await;
        }
        ErrorData::internal_error(self.engine.say(t!("Se perdió la conexión con StatAxis. La próxima llamada volverá a conectar o usará el motor sin interfaz.")), None)
    }
}

impl ServerHandler for Bridge {
    fn get_info(&self) -> ServerConfig {
        self.local.get_info()
    }

    // The catalogue is the same on both sides, so it never needs the network.
    async fn list_tools(&self, r: Option<PaginatedRequestParams>, c: RequestContext<RoleServer>) -> Result<ListToolsResult, ErrorData> {
        self.local.list_tools(r, c).await
    }
    async fn list_prompts(&self, r: Option<PaginatedRequestParams>, c: RequestContext<RoleServer>) -> Result<ListPromptsResult, ErrorData> {
        self.local.list_prompts(r, c).await
    }
    async fn get_prompt(&self, r: GetPromptRequestParams, c: RequestContext<RoleServer>) -> Result<GetPromptResponse, ErrorData> {
        self.local.get_prompt(r, c).await
    }
    async fn list_resource_templates(&self, r: Option<PaginatedRequestParams>, c: RequestContext<RoleServer>) -> Result<ListResourceTemplatesResult, ErrorData> {
        self.local.list_resource_templates(r, c).await
    }

    async fn call_tool(&self, r: CallToolRequestParams, c: RequestContext<RoleServer>) -> Result<CallToolResponse, ErrorData> {
        let peer = match self.remote().await {
            Ok(None) => return self.local.call_tool(r, c).await,
            Ok(Some(p)) => p,
            // Tool errors reach the user of the client; protocol errors may not.
            Err(e) => return Ok(CallToolResult::structured_error(json!({ "error": { "code": "connection", "message": e.message } })).into()),
        };
        // Dropping the forwarded request closes it, which cancels the work.
        tokio::select! {
            answer = peer.call_tool(r) => match answer {
                Ok(v) => Ok(v.into()),
                Err(e) => {
                    let e = self.failure(e).await;
                    Ok(CallToolResult::structured_error(json!({ "error": { "code": "connection", "message": e.message } })).into())
                }
            },
            () = c.ct.cancelled() => Err(ErrorData::internal_error(self.engine.say(t!("Llamada cancelada.")), None)),
        }
    }

    async fn list_resources(&self, r: Option<PaginatedRequestParams>, c: RequestContext<RoleServer>) -> Result<ListResourcesResult, ErrorData> {
        match self.remote().await? {
            None => self.local.list_resources(r, c).await,
            Some(p) => match p.list_resources(r).await {
                Ok(v) => Ok(v),
                Err(e) => Err(self.failure(e).await),
            },
        }
    }

    async fn read_resource(&self, r: ReadResourceRequestParams, c: RequestContext<RoleServer>) -> Result<ReadResourceResponse, ErrorData> {
        match self.remote().await? {
            None => self.local.read_resource(r, c).await,
            Some(p) => match p.read_resource(r).await {
                Ok(v) => Ok(v.into()),
                Err(e) => Err(self.failure(e).await),
            },
        }
    }
}
