//! Analysis engine shared by the desktop interface, the local MCP server and
//! the stdio bridge.

pub mod access;
pub mod api;
pub mod bridge;
pub mod catalog;
pub mod engine;
pub mod http;
pub mod run;
pub mod server;

pub use engine::Engine;

/// Default port of the local server.
pub const DEFAULT_PORT: u16 = 47_831;

/// Limits the data engine to the same number of threads as the numeric pool.
/// It must run before the first dataset is loaded.
pub fn limit_data_threads(threads: usize) {
    if std::env::var_os("POLARS_MAX_THREADS").is_none() {
        std::env::set_var("POLARS_MAX_THREADS", threads.max(1).to_string());
    }
}
