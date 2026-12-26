//! Loads the CLI's settings: an optional JSON config file in the same format
//! as the desktop app's `config.json`, overlaid with environment variables.
//!
//! Precedence, lowest first: built-in defaults, the config file, then the
//! environment (including `.env`). Fields that only make sense in the desktop
//! app (language, auto-launch, update checks, ...) are ignored, so the desktop
//! app's own `config.json` can be used as is.

use std::path::Path;

use anyhow::{Context, Result};
use lanius_core::Config;
use lanius_core::config::DebugMode;
use serde::Deserialize;

/// Which credential the desktop app selected; only that one is used.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum AuthMethod {
    RefreshToken,
    CredsFile,
    CliDb,
    ApiKey,
}

/// The subset of the desktop app's `AppConfig` the CLI understands. Every
/// field is optional, so a hand-written file only needs what it changes.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct FileConfig {
    auth_method: Option<AuthMethod>,
    refresh_token: Option<String>,
    kiro_creds_file: Option<String>,
    kiro_cli_db_file: Option<String>,
    kiro_api_key: Option<String>,
    proxy_api_key: Option<String>,
    server_host: Option<String>,
    server_port: Option<u16>,
    kiro_region: Option<String>,
    vpn_proxy_url: Option<String>,
    first_token_timeout: Option<f32>,
    streaming_read_timeout: Option<f32>,
    truncation_recovery: Option<bool>,
    log_level: Option<String>,
    debug_mode: Option<String>,
    excluded_models: Vec<String>,
    mcp_enabled: bool,
    mcp: lanius_mcp_gateway::Config,
}

/// Everything `lanius` needs to run: the gateway config and the MCP gateway.
#[derive(Debug)]
pub(crate) struct Settings {
    pub gateway: Config,
    /// Whether `/mcp` is served. Off unless the config file turns it on.
    pub mcp_enabled: bool,
    pub mcp: lanius_mcp_gateway::Config,
}

impl Settings {
    /// The MCP configuration the hub should run: the configured servers while
    /// MCP is on, none while it is off.
    pub fn hub_config(&self) -> lanius_mcp_gateway::Config {
        let mut cfg = self.mcp.clone();
        if !self.mcp_enabled {
            cfg.servers.clear();
        }
        cfg
    }
}

/// Reads `path` (when given) and overlays the environment.
///
/// # Examples
///
/// ```ignore
/// let settings = crate::settings::load(Some(Path::new("config.json")))?;
/// ```
pub(crate) fn load(path: Option<&Path>) -> Result<Settings> {
    let file = match path {
        Some(path) => {
            let text = std::fs::read_to_string(path)
                .with_context(|| format!("failed to read config file {}", path.display()))?;
            parse(&text).with_context(|| format!("invalid config file {}", path.display()))?
        }
        None => FileConfig::default(),
    };
    Ok(file.into_settings())
}

fn parse(text: &str) -> Result<FileConfig> {
    let file: FileConfig = serde_json::from_str(text)?;
    file.mcp.validate().context("invalid MCP configuration")?;
    Ok(file)
}

impl FileConfig {
    fn into_settings(self) -> Settings {
        Settings {
            // Environment variables come last so they override the file.
            gateway: self.gateway_config().overlay_env(),
            mcp_enabled: self.mcp_enabled,
            mcp: self.mcp,
        }
    }

    /// Maps the file onto the core config the same way the desktop app does.
    fn gateway_config(&self) -> Config {
        let d = Config::default();
        let mut cfg = Config {
            server_host: non_empty(&self.server_host).unwrap_or(d.server_host),
            server_port: self.server_port.unwrap_or(d.server_port),
            proxy_api_key: non_empty(&self.proxy_api_key).unwrap_or(d.proxy_api_key),
            region: non_empty(&self.kiro_region).unwrap_or(d.region),
            vpn_proxy_url: non_empty(&self.vpn_proxy_url),
            first_token_timeout: secs(self.first_token_timeout).unwrap_or(d.first_token_timeout),
            streaming_read_timeout: secs(self.streaming_read_timeout)
                .unwrap_or(d.streaming_read_timeout),
            truncation_recovery: self.truncation_recovery.unwrap_or(d.truncation_recovery),
            log_level: non_empty(&self.log_level)
                .map(|level| level.to_ascii_uppercase())
                .unwrap_or(d.log_level),
            debug_mode: self
                .debug_mode
                .as_deref()
                .map(parse_debug_mode)
                .unwrap_or(d.debug_mode),
            excluded_models: self.excluded_models.clone(),
            ..d
        };

        let refresh_token = || non_empty(&self.refresh_token);
        let creds_file = || non_empty(&self.kiro_creds_file).map(Into::into);
        let cli_db = || non_empty(&self.kiro_cli_db_file).map(Into::into);
        let api_key = || non_empty(&self.kiro_api_key);
        match self.auth_method {
            // Without a selection, pass every credential on and let the core
            // apply its usual priority, as with environment variables.
            None => {
                cfg.refresh_token = refresh_token();
                cfg.kiro_creds_file = creds_file();
                cfg.kiro_cli_db_file = cli_db();
                cfg.kiro_api_key = api_key();
            }
            Some(AuthMethod::RefreshToken) => cfg.refresh_token = refresh_token(),
            Some(AuthMethod::CredsFile) => cfg.kiro_creds_file = creds_file(),
            Some(AuthMethod::CliDb) => {
                cfg.kiro_cli_db_file = cli_db();
                // Like the desktop app: the kiro-cli database belongs to kiro-cli.
                cfg.sqlite_readonly = true;
            }
            Some(AuthMethod::ApiKey) => cfg.kiro_api_key = api_key(),
        }
        cfg
    }
}

fn non_empty(value: &Option<String>) -> Option<String> {
    value
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn secs(value: Option<f32>) -> Option<std::time::Duration> {
    value
        .filter(|v| v.is_finite() && *v > 0.0)
        .map(|v| std::time::Duration::from_secs_f64(f64::from(v)))
}

fn parse_debug_mode(raw: &str) -> DebugMode {
    match raw.trim().to_ascii_lowercase().as_str() {
        "all" => DebugMode::All,
        "errors" => DebugMode::Errors,
        _ => DebugMode::Off,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// A file as the desktop app writes it, including GUI-only fields.
    const DESKTOP_CONFIG: &str = r#"{
      "auth_method": "cli_db",
      "refresh_token": "stale-token",
      "kiro_creds_file": null,
      "kiro_cli_db_file": "/tmp/data.sqlite3",
      "kiro_api_key": null,
      "proxy_api_key": "sk-desktop",
      "server_host": "0.0.0.0",
      "server_port": 18001,
      "kiro_region": "eu-central-1",
      "vpn_proxy_url": "",
      "first_token_timeout": 20.0,
      "streaming_read_timeout": 0.0,
      "truncation_recovery": false,
      "log_level": "debug",
      "debug_mode": "errors",
      "auto_launch": true,
      "auto_start_server": true,
      "client_id": "cid",
      "language": "zh-CN",
      "auto_check_updates": true,
      "excluded_models": ["glm-5"],
      "mcp_enabled": true,
      "mcp": {
        "idle_timeout": 60,
        "session_ttl": 86400,
        "request_timeout": 300,
        "servers": {
          "fetch": { "enabled": true, "command": "uvx", "args": ["mcp-server-fetch"], "cache_lists": true }
        }
      }
    }"#;

    #[test]
    fn reads_the_desktop_config_file() {
        let file = parse(DESKTOP_CONFIG).expect("desktop config parses");
        let cfg = file.gateway_config();
        assert_eq!(cfg.server_host, "0.0.0.0");
        assert_eq!(cfg.server_port, 18001);
        assert_eq!(cfg.proxy_api_key, "sk-desktop");
        assert_eq!(cfg.region, "eu-central-1");
        assert_eq!(cfg.vpn_proxy_url, None);
        assert_eq!(cfg.first_token_timeout, Duration::from_secs(20));
        assert_eq!(cfg.streaming_read_timeout, Duration::from_secs(300));
        assert!(!cfg.truncation_recovery);
        assert_eq!(cfg.log_level, "DEBUG");
        assert_eq!(cfg.debug_mode, DebugMode::Errors);
        assert_eq!(cfg.excluded_models, ["glm-5"]);
        assert_eq!(cfg.kiro_cli_db_file, Some("/tmp/data.sqlite3".into()));
        assert!(cfg.sqlite_readonly);
        assert_eq!(
            cfg.refresh_token, None,
            "unselected credentials are ignored"
        );

        let settings = file.into_settings();
        assert!(settings.mcp_enabled);
        assert_eq!(settings.mcp.idle_timeout, 60);
        assert_eq!(settings.hub_config().servers.len(), 1);
    }

    #[test]
    fn an_empty_file_means_defaults() {
        let file = parse("{}").expect("empty object");
        let cfg = file.gateway_config();
        let d = Config::default();
        assert_eq!(cfg.server_host, d.server_host);
        assert_eq!(cfg.server_port, d.server_port);
        assert!(!cfg.sqlite_readonly);
        assert!(!file.mcp_enabled);
    }

    #[test]
    fn without_auth_method_every_credential_is_passed_on() {
        let file =
            parse(r#"{"refresh_token": "t", "kiro_api_key": "ksk_a"}"#).expect("credentials");
        let cfg = file.gateway_config();
        assert_eq!(cfg.refresh_token.as_deref(), Some("t"));
        assert_eq!(cfg.kiro_api_key.as_deref(), Some("ksk_a"));
    }

    #[test]
    fn mcp_off_keeps_servers_but_runs_none() {
        let file = parse(r#"{"mcp": {"servers": {"x": {"command": "a"}}}}"#).expect("parse");
        let settings = file.into_settings();
        assert!(!settings.mcp_enabled);
        assert_eq!(settings.mcp.servers.len(), 1);
        assert!(settings.hub_config().servers.is_empty());
    }

    #[test]
    fn rejects_invalid_files() {
        assert!(parse("{ not json").is_err());
        assert!(parse(r#"{"server_port": "x"}"#).is_err());
        assert!(parse(r#"{"auth_method": "password"}"#).is_err());
        assert!(
            parse(r#"{"mcp": {"servers": {"x": {"command": ""}}}}"#).is_err(),
            "MCP servers are validated"
        );
    }
}
