//! `lanius-mcp-gateway` runs MCP servers once and shares them with every
//! agent client over Streamable HTTP.
//!
//! Servers are started on first use and stopped when idle; one process can be
//! shared by all clients, or kept per project or per client session. stdio,
//! Streamable HTTP and legacy HTTP+SSE are supported upstream; clients only ever see plain JSON over Streamable HTTP.
//!
//! The crate has no listener or config file of its own: the Lanius gateway
//! merges [`router`] into its HTTP server (behind its API-key check), and the
//! desktop app and the CLI store [`Config`] in their settings and apply edits at runtime
//! with [`Hub::reload`].

mod aggregate;
mod config;
mod http;
mod hub;
mod jsonrpc;
mod upstream;

pub use self::config::{Config, RemoteTransport, Scope, ServerConfig, valid_name};
pub use self::http::router;
pub use self::hub::{Hub, HubStatus, InstanceStatus, ReloadSummary, ServerStatus};
