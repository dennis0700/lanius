//! MCP gateway configuration: global timeouts plus the `servers` map.
//!
//! The gateway has no config file of its own. The embedding application
//! (the Lanius desktop app or CLI) stores a [`Config`] inside its own settings and
//! hands it to [`crate::Hub::new`] / [`crate::Hub::reload`]. Listening and
//! authentication are also the embedder's job: the routes from
//! [`crate::router`] are merged into the Lanius gateway and protected by its
//! proxy API key.

use std::{collections::BTreeMap, collections::HashMap, path::PathBuf, time::Duration};

use anyhow::{Context, bail};
use serde::{Deserialize, Serialize};

/// How instances of an upstream server are shared between client sessions.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    /// One process shared by every session.
    #[default]
    Shared,
    /// One process per `?project=<path>`; the process runs with that path as cwd.
    Project,
    /// One process per client session (strongly stateful servers such as browsers).
    Session,
}

impl Scope {
    fn is_default(&self) -> bool {
        *self == Self::Shared
    }
}

/// Wire protocol used for `url` servers.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RemoteTransport {
    /// Streamable HTTP (2025-03-26 and later).
    #[default]
    Http,
    /// Legacy HTTP+SSE (2024-11-05).
    Sse,
}

/// Gateway settings and the configured upstream servers.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// Seconds an upstream process may stay idle before being stopped.
    #[serde(default = "default_idle_timeout")]
    pub idle_timeout: u64,
    /// Seconds a client session may stay idle before being forgotten.
    #[serde(default = "default_session_ttl")]
    pub session_ttl: u64,
    /// Seconds to wait for a single upstream response.
    #[serde(default = "default_request_timeout")]
    pub request_timeout: u64,
    #[serde(default)]
    pub servers: BTreeMap<String, ServerConfig>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            idle_timeout: default_idle_timeout(),
            session_ttl: default_session_ttl(),
            request_timeout: default_request_timeout(),
            servers: BTreeMap::new(),
        }
    }
}

/// One upstream MCP server: a local stdio process (`command`) or a remote
/// endpoint (`url`).
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ServerConfig {
    /// Disabled servers keep their configuration but cannot be used.
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Executable for a stdio server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    /// Remote server URL: the MCP endpoint for `http`, the `GET /sse` stream for `sse`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Protocol for `url`; defaults to Streamable HTTP.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transport: Option<RemoteTransport>,
    /// Extra HTTP headers sent to `url` (e.g. `Authorization`).
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub headers: HashMap<String, String>,
    /// Arguments; `{project}` is replaced by the project path for `scope = "project"`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    /// Environment variables.
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub env: HashMap<String, String>,
    /// Working directory for `shared`/`session` scope.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Scope::is_default")]
    pub scope: Scope,
    /// Overrides the global `idle_timeout` for this server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idle_timeout: Option<u64>,
    /// Cache `*/list` results so clients can list tools without spawning the process.
    #[serde(default = "default_true")]
    pub cache_lists: bool,
}

impl ServerConfig {
    /// Checks that the entry is a coherent `command` or `url` server.
    ///
    /// # Examples
    ///
    /// ```ignore
    /// server.check()?;
    /// ```
    pub fn check(&self) -> anyhow::Result<()> {
        match (&self.command, &self.url) {
            (Some(_), Some(_)) => bail!("set exactly one of `command` or `url`"),
            (None, None) => bail!("missing `command` or `url`"),
            (Some(cmd), None) => {
                if cmd.trim().is_empty() {
                    bail!("empty command");
                }
                if !self.headers.is_empty() || self.transport.is_some() {
                    bail!("`headers` and `transport` only apply to `url` servers");
                }
            }
            (None, Some(url)) => {
                let parsed =
                    reqwest::Url::parse(url).with_context(|| format!("invalid url `{url}`"))?;
                if !matches!(parsed.scheme(), "http" | "https") {
                    bail!("url must be http(s): `{url}`");
                }
                if !self.args.is_empty() || !self.env.is_empty() || self.cwd.is_some() {
                    bail!("`args`, `env` and `cwd` do not apply to `url` servers");
                }
                if self.scope == Scope::Project {
                    bail!("scope = \"project\" needs a local process; use `command`");
                }
            }
        }
        Ok(())
    }
}

fn default_idle_timeout() -> u64 {
    600
}
fn default_session_ttl() -> u64 {
    86_400
}
fn default_request_timeout() -> u64 {
    300
}
fn default_true() -> bool {
    true
}

impl Config {
    /// Validates every server entry.
    ///
    /// # Examples
    ///
    /// ```ignore
    /// cfg.validate()?;
    /// ```
    pub fn validate(&self) -> anyhow::Result<()> {
        for (name, server) in &self.servers {
            Self::check_server(name, server)?;
        }
        Ok(())
    }

    /// Validates a server name together with its definition. Names become a
    /// URL path segment and the `<server>__` tool prefix, so they are limited
    /// to ASCII letters, digits, `-`, `_` and `.`.
    ///
    /// # Examples
    ///
    /// ```ignore
    /// Config::check_server("fetch", &server)?;
    /// ```
    pub fn check_server(name: &str, server: &ServerConfig) -> anyhow::Result<()> {
        if !valid_name(name) {
            bail!(
                "invalid server name `{name}`: use letters, digits, `-`, `_` or `.` \
                 (at most 64 characters)"
            );
        }
        server.check().with_context(|| format!("server `{name}`"))
    }

    pub fn idle_timeout(&self) -> Duration {
        Duration::from_secs(self.idle_timeout)
    }
    pub fn session_ttl(&self) -> Duration {
        Duration::from_secs(self.session_ttl)
    }
    pub fn request_timeout(&self) -> Duration {
        Duration::from_secs(self.request_timeout)
    }

    /// Parses and validates a TOML snippet (tests only).
    #[cfg(test)]
    pub(crate) fn parse(text: &str) -> anyhow::Result<Self> {
        let cfg: Self = toml::from_str(text)?;
        cfg.validate()?;
        Ok(cfg)
    }
}

/// Whether `name` is usable as a server name.
///
/// # Examples
///
/// ```ignore
/// assert!(valid_name("aws-mcp"));
/// assert!(!valid_name("a/b"));
/// ```
pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_defaults_and_servers() {
        let cfg = Config::parse(
            r#"
            [servers.fetch]
            command = "uvx"
            args = ["mcp-server-fetch"]

            [servers.cg]
            command = "codegraph"
            scope = "project"
            idle_timeout = 30
            "#,
        )
        .expect("valid config");
        assert_eq!(cfg.idle_timeout, 600);
        assert_eq!(cfg.servers["fetch"].scope, Scope::Shared);
        assert!(cfg.servers["fetch"].cache_lists);
        assert_eq!(cfg.servers["cg"].scope, Scope::Project);
        assert_eq!(cfg.servers["cg"].idle_timeout, Some(30));
        assert!(cfg.servers["cg"].enabled);
        let off = Config::parse("[servers.x]\ncommand = \"a\"\nenabled = false").expect("parse");
        assert!(!off.servers["x"].enabled);
    }

    #[test]
    fn parses_sse_servers() {
        let cfg = Config::parse(
            r#"
            [servers.remote]
            url = "http://127.0.0.1:9000/sse"
            transport = "sse"
            headers = { Authorization = "Bearer x" }
            scope = "session"

            [servers.modern]
            url = "https://example.com/mcp"
            "#,
        )
        .expect("valid config");
        let r = &cfg.servers["remote"];
        assert_eq!(r.url.as_deref(), Some("http://127.0.0.1:9000/sse"));
        assert_eq!(r.headers["Authorization"], "Bearer x");
        assert!(r.command.is_none());
        assert_eq!(r.transport, Some(RemoteTransport::Sse));
        assert_eq!(cfg.servers["modern"].transport, None);
    }

    #[test]
    fn round_trips_through_json_omitting_defaults() {
        let cfg = Config::parse(
            "[servers.remote]\nurl = \"https://h/mcp\"\nheaders = { K = \"v\" }\n\
             scope = \"session\"\n[servers.fetch]\ncommand = \"uvx\"\n",
        )
        .expect("parse");
        let json = serde_json::to_value(&cfg).expect("serialize");
        let fetch = &json["servers"]["fetch"];
        assert_eq!(
            fetch,
            &serde_json::json!({"enabled": true, "command": "uvx", "cache_lists": true})
        );
        let back: Config = serde_json::from_value(json).expect("deserialize");
        assert_eq!(back, cfg);

        let empty: Config = serde_json::from_str("{}").expect("defaults");
        assert_eq!(empty, Config::default());
    }

    #[test]
    fn rejects_bad_input() {
        assert!(Config::parse("[servers.x]\ncommand = \"\"").is_err());
        assert!(Config::parse("[servers.x]\ncommand = \"a\"\nbogus = 1").is_err());
        assert!(Config::parse("[servers.x]\nscope = \"shared\"").is_err());
        assert!(Config::parse("[servers.x]\ncommand = \"a\"\nurl = \"http://h/sse\"").is_err());
        assert!(Config::parse("[servers.x]\nurl = \"ftp://h/sse\"").is_err());
        assert!(Config::parse("[servers.x]\nurl = \"http://h\"\ntransport = \"ws\"").is_err());
        assert!(Config::parse("[servers.x]\ncommand = \"a\"\ntransport = \"sse\"").is_err());
        assert!(Config::parse("[servers.x]\nurl = \"http://h/sse\"\nscope = \"project\"").is_err());
        assert!(Config::parse("[servers.x]\nurl = \"http://h/sse\"\nargs = [\"a\"]").is_err());
        assert!(Config::parse("[servers.x]\ncommand = \"a\"\nheaders = { A = \"b\" }").is_err());
        assert!(Config::parse("[servers.x]\ncommand = \"a\"\nwasm = \"/p.wasm\"").is_err());
        assert!(Config::parse("[servers.\"a/b\"]\ncommand = \"a\"").is_err());
        assert!(Config::parse("[servers.\"a b\"]\ncommand = \"a\"").is_err());
    }

    #[test]
    fn server_names() {
        assert!(valid_name("aws-mcp"));
        assert!(valid_name("my_server.v2"));
        assert!(!valid_name(""));
        assert!(!valid_name("a/b"));
        assert!(!valid_name("a?b"));
        assert!(!valid_name(&"x".repeat(65)));
    }
}
