//! MCP page logic: conversion between the MCP server form / list rows and
//! [`lanius_mcp_gateway::ServerConfig`], and client connection snippets.
//!
//! Everything here is a pure function, so the
//! rules can be unit-tested without a UI. `controller.rs` owns the state and
//! decides when to call these; the MCP servers themselves are stored in
//! [`crate::config::AppConfig::mcp`].

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use crate::types::{McpServerForm, McpServerRow};
use lanius_mcp_gateway::{Config as McpConfig, HubStatus, RemoteTransport, Scope, ServerConfig};

/// Converts a form-validation failure into the translation key shown to the
/// user, plus any `{name}`-style arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormError {
    pub key: &'static str,
    pub detail: String,
}

impl FormError {
    fn new(key: &'static str) -> Self {
        Self {
            key,
            detail: String::new(),
        }
    }

    fn with(key: &'static str, detail: impl Into<String>) -> Self {
        Self {
            key,
            detail: detail.into(),
        }
    }
}

/// Splits text into trimmed, non-empty lines.
fn lines(text: &str) -> Vec<String> {
    text.lines()
        .map(|l| l.trim().to_owned())
        .filter(|l| !l.is_empty())
        .collect()
}

/// Joins a map back into `KEY<sep>VALUE` lines, sorted for stability.
fn join_pairs(map: &HashMap<String, String>, sep: &str) -> String {
    let mut pairs: Vec<_> = map.iter().collect();
    pairs.sort();
    pairs
        .into_iter()
        .map(|(k, v)| format!("{k}{sep}{v}"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Parses `KEY<sep>VALUE` lines; the key must be non-empty.
fn parse_pairs(
    text: &str,
    sep: char,
    error: &'static str,
) -> Result<HashMap<String, String>, FormError> {
    let mut out = HashMap::new();
    for line in lines(text) {
        match line.split_once(sep) {
            Some((key, value)) if !key.trim().is_empty() => {
                out.insert(key.trim().to_owned(), value.trim().to_owned());
            }
            _ => return Err(FormError::with(error, line)),
        }
    }
    Ok(out)
}

fn path_text(path: Option<&Path>) -> String {
    path.map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn non_empty(text: &str) -> Option<String> {
    let t = text.trim();
    (!t.is_empty()).then(|| t.to_owned())
}

fn scope_str(scope: Scope) -> &'static str {
    match scope {
        Scope::Shared => "shared",
        Scope::Project => "project",
        Scope::Session => "session",
    }
}

fn kind_of(server: &ServerConfig) -> &'static str {
    if server.url.is_some() {
        "url"
    } else {
        "command"
    }
}

/// An empty "add server" form.
///
/// # Examples
///
/// ```ignore
/// let form = crate::mcp::blank_form();
/// ```
pub fn blank_form() -> McpServerForm {
    McpServerForm {
        original_name: String::new(),
        name: String::new(),
        kind: "command".into(),
        enabled: true,
        command: String::new(),
        args: String::new(),
        env: String::new(),
        cwd: String::new(),
        url: String::new(),
        transport: "http".into(),
        headers: String::new(),
        scope: "shared".into(),
        idle_timeout: String::new(),
        cache_lists: true,
    }
}

/// Fills the edit form from an existing server.
///
/// # Examples
///
/// ```ignore
/// let form = crate::mcp::to_form("fetch", &server);
/// ```
pub fn to_form(name: &str, s: &ServerConfig) -> McpServerForm {
    McpServerForm {
        original_name: name.into(),
        name: name.into(),
        kind: kind_of(s).into(),
        enabled: s.enabled,
        command: s.command.clone().unwrap_or_default(),
        args: s.args.join("\n"),
        env: join_pairs(&s.env, "="),
        cwd: path_text(s.cwd.as_deref()),
        url: s.url.clone().unwrap_or_default(),
        transport: match s.transport.unwrap_or_default() {
            RemoteTransport::Http => "http",
            RemoteTransport::Sse => "sse",
        }
        .into(),
        headers: join_pairs(&s.headers, ": "),
        scope: scope_str(s.scope).into(),
        idle_timeout: s.idle_timeout.map(|v| v.to_string()).unwrap_or_default(),
        cache_lists: s.cache_lists,
    }
}

/// Validates the form into a server entry. Only the fields of the selected
/// kind are used, so values typed under another kind are dropped.
///
/// # Examples
///
/// ```ignore
/// let (name, server) = crate::mcp::from_form(&form)?;
/// ```
pub fn from_form(f: &McpServerForm) -> Result<(String, ServerConfig), FormError> {
    let name = f.name.trim().to_owned();
    if name.is_empty() {
        return Err(FormError::new("mcpErrNameRequired"));
    }
    if !lanius_mcp_gateway::valid_name(&name) {
        return Err(FormError::new("mcpErrNameInvalid"));
    }
    let idle_timeout = match f.idle_timeout.trim() {
        "" => None,
        raw => Some(
            raw.parse::<u64>()
                .map_err(|_| FormError::new("mcpErrIdleTimeout"))?,
        ),
    };
    let scope = match f.scope.as_str() {
        "project" => Scope::Project,
        "session" => Scope::Session,
        _ => Scope::Shared,
    };

    let mut server = ServerConfig {
        enabled: f.enabled,
        command: None,
        url: None,
        transport: None,
        headers: HashMap::new(),
        args: Vec::new(),
        env: HashMap::new(),
        cwd: None,
        scope,
        idle_timeout,
        cache_lists: f.cache_lists,
    };

    match f.kind.as_str() {
        "url" => {
            if scope == Scope::Project {
                return Err(FormError::new("mcpErrProjectScope"));
            }
            server.url =
                Some(non_empty(&f.url).ok_or_else(|| FormError::new("mcpErrUrlRequired"))?);
            server.transport = (f.transport.as_str() == "sse").then_some(RemoteTransport::Sse);
            server.headers = parse_pairs(&f.headers, ':', "mcpErrHeaders")?;
        }
        _ => {
            server.command =
                Some(non_empty(&f.command).ok_or_else(|| FormError::new("mcpErrCommandRequired"))?);
            server.args = lines(&f.args);
            server.env = parse_pairs(&f.env, '=', "mcpErrEnv")?;
            server.cwd = non_empty(&f.cwd).map(PathBuf::from);
        }
    }

    McpConfig::check_server(&name, &server)
        .map_err(|e| FormError::with("mcpErrInvalid", format!("{e:#}")))?;
    Ok((name, server))
}

/// Applies a validated form to `servers`: renames when the name changed and
/// rejects a name already used by another server.
///
/// # Examples
///
/// ```ignore
/// crate::mcp::upsert(&mut config.mcp.servers, &form)?;
/// ```
pub fn upsert(
    servers: &mut BTreeMap<String, ServerConfig>,
    form: &McpServerForm,
) -> Result<String, FormError> {
    let (name, server) = from_form(form)?;
    let original = form.original_name.trim();
    if name != original && servers.contains_key(&name) {
        return Err(FormError::with("mcpErrNameTaken", name));
    }
    if !original.is_empty() && original != name {
        servers.remove(original);
    }
    servers.insert(name.clone(), server);
    Ok(name)
}

/// One-line summary of what a server runs, for the list.
fn target_text(s: &ServerConfig) -> String {
    if let Some(url) = &s.url {
        return url.clone();
    }
    let mut parts = vec![s.command.clone().unwrap_or_default()];
    parts.extend(s.args.iter().cloned());
    parts.join(" ")
}

fn transport_label(s: &ServerConfig) -> &'static str {
    match (&s.url, s.transport.unwrap_or_default()) {
        (Some(_), RemoteTransport::Http) => "HTTP",
        (Some(_), RemoteTransport::Sse) => "SSE",
        (None, _) => "STDIO",
    }
}

/// Builds the list rows from the saved servers and the hub's runtime state.
/// `running_label` formats a running-instance count ("2 running").
///
/// # Examples
///
/// ```ignore
/// let rows = crate::mcp::server_rows(&config.mcp, &status, |n| format!("{n} running"));
/// ```
pub fn server_rows(
    cfg: &McpConfig,
    status: &HubStatus,
    running_label: impl Fn(usize) -> String,
) -> Vec<McpServerRow> {
    cfg.servers
        .iter()
        .map(|(name, s)| {
            let running = status
                .instances
                .iter()
                .filter(|i| &i.server == name && i.running)
                .count();
            let pids: Vec<String> = status
                .instances
                .iter()
                .filter(|i| &i.server == name)
                .filter_map(|i| i.pid.map(|p| p.to_string()))
                .collect();
            let mut runtime = if running > 0 {
                running_label(running)
            } else {
                String::new()
            };
            if !pids.is_empty() {
                runtime.push_str(&format!(" · PID {}", pids.join(", ")));
            }
            McpServerRow {
                name: name.as_str().into(),
                transport: transport_label(s).into(),
                scope: scope_str(s.scope).into(),
                target: target_text(s),
                enabled: s.enabled,
                runtime,
                running: running > 0,
            }
        })
        .collect()
}

/// Which client a connection snippet is for, by tab index.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Client {
    OpenCode,
    ClaudeCode,
    Codex,
    Generic,
}

impl Client {
    pub fn from_index(index: i32) -> Self {
        match index {
            1 => Self::ClaudeCode,
            2 => Self::Codex,
            3 => Self::Generic,
            _ => Self::OpenCode,
        }
    }
}

/// The aggregate endpoint URL clients connect to.
///
/// # Examples
///
/// ```ignore
/// assert_eq!(crate::mcp::endpoint("0.0.0.0", 18000), "http://127.0.0.1:18000/mcp");
/// ```
pub fn endpoint(host: &str, port: u16) -> String {
    let host = if host == "0.0.0.0" { "127.0.0.1" } else { host };
    format!("http://{host}:{port}/mcp")
}

/// Renders the configuration a client needs to use the aggregate `/mcp`
/// endpoint on the gateway, authenticated with the gateway's API key.
///
/// # Examples
///
/// ```ignore
/// let text = crate::mcp::client_snippet(Client::ClaudeCode, "127.0.0.1", 18000, "sk-...");
/// assert!(text.contains("claude mcp add"));
/// ```
pub fn client_snippet(client: Client, host: &str, port: u16, api_key: &str) -> String {
    let url = endpoint(host, port);
    let key = if api_key.is_empty() {
        "YOUR_API_KEY"
    } else {
        api_key
    };
    match client {
        Client::OpenCode => format!(
            r#"// opencode.json
{{
  "mcp": {{
    "lanius": {{
      "type": "remote",
      "url": "{url}",
      "headers": {{ "Authorization": "Bearer {key}" }}
    }}
  }}
}}"#
        ),
        Client::ClaudeCode => format!(
            r#"claude mcp add --transport http lanius {url} \
  --header "Authorization: Bearer {key}""#
        ),
        Client::Codex => format!(
            r#"# ~/.codex/config.toml
[mcp_servers.lanius]
url = "{url}"
bearer_token_env_var = "LANIUS_API_KEY"

# then, in the shell that starts codex:
export LANIUS_API_KEY="{key}""#
        ),
        Client::Generic => format!(
            r#"# Every enabled server's tools, named <server>__<tool>:
{url}

# One server only:
{url}/<server>

# Servers with scope "project" need the project path:
{url}?project=/absolute/path/to/project

# Header for every request:
Authorization: Bearer {key}"#
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn form() -> McpServerForm {
        McpServerForm {
            name: "fetch".into(),
            command: "uvx".into(),
            ..blank_form()
        }
    }

    fn err(f: &McpServerForm) -> &'static str {
        from_form(f).expect_err("must fail").key
    }

    #[test]
    fn validates_names_and_required_fields() {
        assert_eq!(
            err(&McpServerForm {
                name: " ".into(),
                ..form()
            }),
            "mcpErrNameRequired"
        );
        assert_eq!(
            err(&McpServerForm {
                name: "a/b".into(),
                ..form()
            }),
            "mcpErrNameInvalid"
        );
        assert_eq!(
            err(&McpServerForm {
                command: "".into(),
                ..form()
            }),
            "mcpErrCommandRequired"
        );
        assert_eq!(
            err(&McpServerForm {
                idle_timeout: "1.5".into(),
                ..form()
            }),
            "mcpErrIdleTimeout"
        );
        assert_eq!(
            err(&McpServerForm {
                kind: "url".into(),
                ..form()
            }),
            "mcpErrUrlRequired"
        );
        assert_eq!(
            err(&McpServerForm {
                kind: "url".into(),
                url: "https://h/mcp".into(),
                scope: "project".into(),
                ..form()
            }),
            "mcpErrProjectScope"
        );
        assert_eq!(
            err(&McpServerForm {
                kind: "url".into(),
                url: "ftp://h".into(),
                ..form()
            }),
            "mcpErrInvalid"
        );
        let bad_env = from_form(&McpServerForm {
            env: "NOEQUALS".into(),
            ..form()
        })
        .expect_err("must fail");
        assert_eq!(bad_env, FormError::with("mcpErrEnv", "NOEQUALS"));
    }

    #[test]
    fn parses_each_kind_and_drops_other_kinds_fields() {
        let (name, s) = from_form(&McpServerForm {
            args: "mcp-server-fetch\n\n--flag\n".into(),
            env: "K=v\nFOO = bar baz".into(),
            cwd: " /tmp ".into(),
            url: "https://ignored".into(),
            headers: "X: 1".into(),
            idle_timeout: "30".into(),
            ..form()
        })
        .expect("command");
        assert_eq!(name, "fetch");
        assert_eq!(s.command.as_deref(), Some("uvx"));
        assert_eq!(s.args, ["mcp-server-fetch", "--flag"]);
        assert_eq!(s.env["FOO"], "bar baz");
        assert_eq!(s.cwd, Some(PathBuf::from("/tmp")));
        assert!(s.url.is_none() && s.headers.is_empty());
        assert_eq!(s.idle_timeout, Some(30));

        let (_, s) = from_form(&McpServerForm {
            kind: "url".into(),
            url: " https://h/mcp ".into(),
            transport: "sse".into(),
            headers: "Authorization: Bearer x".into(),
            scope: "session".into(),
            ..form()
        })
        .expect("url");
        assert_eq!(s.url.as_deref(), Some("https://h/mcp"));
        assert_eq!(s.transport, Some(RemoteTransport::Sse));
        assert_eq!(s.headers["Authorization"], "Bearer x");
        assert!(s.command.is_none() && s.args.is_empty());
        assert_eq!(s.scope, Scope::Session);
    }

    #[test]
    fn form_round_trips() {
        let (name, server) = from_form(&McpServerForm {
            args: "mcp-server-fetch".into(),
            env: "B=2\nA=1".into(),
            cwd: "/tmp".into(),
            scope: "session".into(),
            enabled: false,
            cache_lists: false,
            ..form()
        })
        .expect("ok");
        let back = to_form(&name, &server);
        assert_eq!(back.env, "A=1\nB=2");
        assert_eq!(from_form(&back).expect("again"), (name, server));
    }

    #[test]
    fn upsert_renames_and_refuses_duplicates() {
        let mut servers = BTreeMap::new();
        upsert(&mut servers, &form()).expect("add");
        upsert(
            &mut servers,
            &McpServerForm {
                name: "git".into(),
                ..form()
            },
        )
        .expect("add");
        let dup = McpServerForm {
            original_name: "fetch".into(),
            name: "git".into(),
            ..form()
        };
        assert_eq!(
            upsert(&mut servers, &dup).expect_err("dup").key,
            "mcpErrNameTaken"
        );
        let rename = McpServerForm {
            original_name: "fetch".into(),
            name: "fetch2".into(),
            ..form()
        };
        upsert(&mut servers, &rename).expect("rename");
        assert_eq!(servers.keys().collect::<Vec<_>>(), ["fetch2", "git"]);
    }

    #[test]
    fn rows_combine_config_and_runtime() {
        let mut cfg = McpConfig::default();
        upsert(
            &mut cfg.servers,
            &McpServerForm {
                args: "mcp-server-fetch".into(),
                ..form()
            },
        )
        .expect("add");
        let status = HubStatus {
            instances: vec![lanius_mcp_gateway::InstanceStatus {
                server: "fetch".into(),
                instance: String::new(),
                running: true,
                pid: Some(42),
                inflight: 0,
                idle_secs: 0,
                sessions: 1,
                cached: Vec::new(),
            }],
            ..HubStatus::default()
        };
        let rows = server_rows(&cfg, &status, |n| format!("{n} running"));
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].target, "uvx mcp-server-fetch");
        assert_eq!(rows[0].transport, "STDIO");
        assert_eq!(rows[0].runtime, "1 running · PID 42");
        assert!(rows[0].running);
    }

    #[test]
    fn snippets_point_at_the_mcp_endpoint() {
        for (i, needle) in [
            (0, "\"type\": \"remote\""),
            (1, "claude mcp add --transport http"),
            (2, "bearer_token_env_var"),
            (3, "?project="),
        ] {
            let text = client_snippet(Client::from_index(i), "0.0.0.0", 18000, "sk-abc");
            assert!(text.contains("http://127.0.0.1:18000/mcp"), "{text}");
            assert!(text.contains("sk-abc"), "{text}");
            assert!(text.contains(needle), "{text}");
        }
        assert!(client_snippet(Client::Generic, "127.0.0.1", 1, "").contains("YOUR_API_KEY"));
    }
}
