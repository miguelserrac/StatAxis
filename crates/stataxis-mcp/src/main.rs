//! `stataxis-mcp`: stdio bridge for MCP clients.

use rmcp::{transport::stdio, ServiceExt};
use stataxis_mcp::{access::AccessPolicy, bridge::Bridge, http::HttpServer, limit_data_threads, Engine, DEFAULT_PORT};
use std::path::PathBuf;
use std::process::ExitCode;

const HELP: &str = "stataxis-mcp: puente MCP de StatAxis

Uso: stataxis-mcp [opciones]

Sin opciones habla MCP por la entrada y la salida estándar. Si StatAxis está
abierto reenvía las llamadas a la aplicación; si no, usa un motor propio.

  --port <n>       Puerto local de la aplicación (47831)
  --token <texto>  Token de acceso; también en la variable STATAXIS_MCP_TOKEN
  --allow <ruta>   Carpeta permitida para leer y escribir; se puede repetir
  --headless       No busca la aplicación abierta
  --http           Sirve MCP por HTTP en 127.0.0.1 sin abrir la interfaz
  --version        Muestra la versión
  --help           Muestra esta ayuda";

#[derive(Debug, PartialEq)]
struct Options {
    port: u16,
    token: Option<String>,
    folders: Vec<PathBuf>,
    headless: bool,
    http: bool,
}

fn parse(mut args: impl Iterator<Item = String>) -> Result<Options, String> {
    let mut o = Options { port: DEFAULT_PORT, token: None, folders: vec![], headless: false, http: false };
    while let Some(a) = args.next() {
        let mut value = || args.next().ok_or_else(|| format!("Falta el valor de {a}."));
        match a.as_str() {
            "--port" => o.port = value()?.parse().map_err(|_| "El puerto debe ser un número entre 1 y 65535.".to_string())?,
            "--token" => o.token = Some(value()?),
            "--allow" => o.folders.push(PathBuf::from(value()?)),
            "--headless" => o.headless = true,
            "--http" => o.http = true,
            other => return Err(format!("Opción desconocida: {other}. Usa --help para ver las disponibles.")),
        }
    }
    if let Some(f) = o.folders.iter().find(|f| !f.is_dir()) {
        return Err(format!("La carpeta permitida «{}» no existe.", f.display()));
    }
    Ok(o)
}

async fn serve(o: Options) -> Result<(), String> {
    let engine = Engine::new().map_err(|e| e.to_string())?;
    engine.set_access(AccessPolicy { folders: o.folders });
    if o.http {
        let server = HttpServer::start(engine, o.port, o.token).await.map_err(|e| e.to_string())?;
        eprintln!("MCP disponible en http://127.0.0.1:{}/mcp", server.port());
        tokio::signal::ctrl_c().await.map_err(|e| e.to_string())?;
        server.stop().await;
        return Ok(());
    }
    let bridge = Bridge::new(engine, o.port, o.token, o.headless);
    let service = bridge.serve(stdio()).await.map_err(|e| e.to_string())?;
    service.waiting().await.map_err(|e| e.to_string())?;
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("{HELP}");
        return ExitCode::SUCCESS;
    }
    if args.iter().any(|a| a == "--version") {
        println!("stataxis-mcp {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    // Standard output belongs to the protocol, so logs go to standard error.
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "warn".into()))
        .init();
    limit_data_threads(stataxis_core::compute::default_threads());
    let run = parse(args.into_iter()).and_then(|mut o| {
        o.token = o.token.or_else(|| std::env::var("STATAXIS_MCP_TOKEN").ok()).filter(|t| !t.is_empty());
        let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().map_err(|e| e.to_string())?;
        runtime.block_on(serve(o))
    });
    match run {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options() {
        let p = |s: &str| parse(s.split_whitespace().map(String::from));
        assert_eq!(p("").unwrap().port, DEFAULT_PORT);
        let o = p("--port 5000 --token abc --headless --allow /").unwrap();
        assert_eq!((o.port, o.token.as_deref(), o.headless, o.folders.len()), (5000, Some("abc"), true, 1));
        for bad in ["--port x", "--port", "--nada", "--allow /no/existe"] {
            assert!(p(bad).is_err(), "{bad}");
        }
    }
}
