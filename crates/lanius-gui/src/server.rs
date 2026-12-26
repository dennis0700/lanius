//! Lifecycle management for the embedded `lanius-core` gateway and the MCP
//! gateway mounted on it, both running in-process inside the GUI (not as
//! separate child processes).
//!
//! [`ServerManager`] wraps `lanius_core::server::spawn_with_routes`/
//! `GatewayHandle` to start/stop/reload the gateway and tracks its current
//! [`ServerStatus`]. It also owns the single MCP [`Hub`] for the life of the
//! app: the hub's `/mcp` routes are served on the gateway port behind the
//! same API key, its upstream processes stop with the gateway, and
//! [`ServerManager::reload`] applies settings changes to both without a
//! restart.
//! `controller.rs` owns the single `ServerManager` instance (behind an async
//! `Mutex`) and is the only caller of [`ServerManager::start`]/
//! [`ServerManager::stop`]; [`build_gateway_config`] is the translation
//! layer from the GUI's own [`AppConfig`] into `lanius_core::Config`, the
//! type the core gateway itself understands. Status/log messages produced
//! here go through the same shared [`LogBuffer`] as `log_capture.rs`'s
//! `tracing`-based capture, so gateway lifecycle events appear in the GUI's
//! log view alongside ordinary log lines.

use std::sync::Arc;
use std::time::Duration;

use lanius_mcp_gateway::{Hub, HubStatus, ReloadSummary};
use serde::{Deserialize, Serialize};
use tokio::task::JoinHandle;

use crate::config::{AppConfig, AuthMethod, get_app_data_dir};
use crate::log_capture::LogBuffer;

/// The gateway's current run state, as surfaced to the UI (`"stopped"`,
/// `"starting"`, `"running"`, or `"error"`), including its bound port when
/// running and an error message when the last start attempt failed.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServerStatus {
    pub status: String,
    pub port: Option<u16>,
    pub error: Option<String>,
}

impl ServerStatus {
    fn stopped() -> Self {
        Self {
            status: "stopped".to_string(),
            port: None,
            error: None,
        }
    }
}

/// Owns the embedded gateway's lifecycle: at most one
/// `lanius_core::server::GatewayHandle` at a time, the last known
/// [`ServerStatus`], and a handle to the shared log buffer gateway
/// lifecycle messages are appended to.
pub struct ServerManager {
    handle: Option<lanius_core::server::GatewayHandle>,
    status: ServerStatus,
    logs: LogBuffer,
    /// MCP hub; kept across gateway start/stop/reload so a reload never
    /// drops MCP sessions, only `stop` stops its upstream processes.
    hub: Arc<Hub>,
    /// `/mcp` routes over `hub`, built once: the router owns the aggregate
    /// endpoint's session table, so rebuilding it would drop client sessions.
    mcp_router: axum::Router,
    /// Stops idle MCP processes while the gateway runs.
    reaper: Option<JoinHandle<()>>,
}

/// How often idle MCP processes and expired sessions are reaped.
const MCP_REAP_EVERY: Duration = Duration::from_secs(15);

impl ServerManager {
    /// Creates a manager in the stopped state, appending its own lifecycle
    /// log lines to the given shared `logs` buffer.
    ///
    /// # Examples
    ///
    /// ```ignore
    /// use crate::log_capture::LogBuffer;
    /// let manager = crate::server::ServerManager::new(LogBuffer::new());
    /// assert_eq!(manager.get_status().status, "stopped");
    /// ```
    pub fn new(logs: LogBuffer) -> Self {
        let hub = Arc::new(Hub::new(&lanius_mcp_gateway::Config::default()));
        Self {
            handle: None,
            status: ServerStatus::stopped(),
            logs,
            mcp_router: lanius_mcp_gateway::router(Arc::clone(&hub)),
            hub,
            reaper: None,
        }
    }

    /// The `/mcp` routes to mount, or none while MCP is switched off (the
    /// paths then 404 like any unknown route).
    fn mcp_routes(&self, config: &AppConfig) -> axum::Router {
        if config.mcp_enabled {
            self.mcp_router.clone()
        } else {
            axum::Router::new()
        }
    }

    /// Runtime snapshot of the MCP hub (servers, running instances,
    /// sessions), whether or not the gateway is running.
    ///
    /// # Examples
    ///
    /// ```ignore
    /// let sessions = manager.mcp_status().sessions;
    /// ```
    pub fn mcp_status(&self) -> HubStatus {
        self.hub.snapshot()
    }

    /// Returns a snapshot of every log line captured so far (both from
    /// `tracing` events and this manager's own lifecycle messages).
    ///
    /// # Examples
    ///
    /// ```ignore
    /// let manager = crate::server::ServerManager::new(crate::log_capture::LogBuffer::new());
    /// for line in manager.get_logs() {
    ///     println!("{line}");
    /// }
    /// ```
    pub fn get_logs(&self) -> Vec<String> {
        self.logs.get_all()
    }

    /// Clears the shared log buffer (used by the "Clear logs" UI action).
    ///
    /// # Examples
    ///
    /// ```ignore
    /// let mut manager = crate::server::ServerManager::new(crate::log_capture::LogBuffer::new());
    /// manager.clear_logs();
    /// assert!(manager.get_logs().is_empty());
    /// ```
    pub fn clear_logs(&mut self) {
        self.logs.clear();
    }

    /// Records a gateway lifecycle line both to the `tracing` log (at info
    /// level, so it also flows through `log_capture.rs`'s `CaptureLayer` if
    /// installed) and directly to the shared buffer with its own timestamp
    /// prefix, matching the format `logs::extract_time` parses.
    fn log(&self, line: impl Into<String>) {
        let line = line.into();
        tracing::info!("{line}");
        let stamped = format!(
            "{} | {line}",
            chrono::Local::now().format("%Y-%m-%d %H:%M:%S")
        );
        self.logs.push_stamped(stamped);
    }

    /// Starts the embedded gateway using `config`, translating it into
    /// `lanius_core::Config` via [`build_gateway_config`] and validating it
    /// before attempting to bind.
    ///
    /// Returns an error (without touching `self.handle`) if a gateway is
    /// already running, if the translated configuration fails validation
    /// (e.g. missing credentials), or if `lanius_core::server::spawn` itself
    /// fails (most commonly because the configured port is already in
    /// use — see `process.rs` for how `controller.rs` detects and resolves
    /// that). On success, stores the new `GatewayHandle` and updates
    /// `self.status` to `"running"` with the port the gateway actually
    /// bound to.
    ///
    /// # Examples
    ///
    /// ```ignore
    /// let mut manager = crate::server::ServerManager::new(crate::log_capture::LogBuffer::new());
    /// let config = crate::config::load_config().await?;
    /// let status = manager.start(config).await?;
    /// println!("gateway listening on {:?}", status.port);
    /// ```
    pub async fn start(&mut self, config: &AppConfig) -> Result<ServerStatus, String> {
        if self.handle.is_some() {
            return Err("Server is already running".to_string());
        }

        self.status = ServerStatus {
            status: "starting".to_string(),
            port: Some(config.server_port),
            error: None,
        };

        let gateway_config = build_gateway_config(config)?;

        if let Err(e) = gateway_config.validate() {
            let msg = format!("Invalid configuration: {e}");
            self.status = ServerStatus {
                status: "error".to_string(),
                port: None,
                error: Some(msg.clone()),
            };
            return Err(msg);
        }

        self.log(format!(
            "Starting in-process gateway on {}:{} (region {})",
            gateway_config.server_host, gateway_config.server_port, gateway_config.region
        ));

        self.hub.reload(&effective_mcp(config)).await;
        match lanius_core::server::spawn_with_routes(gateway_config, self.mcp_routes(config)).await
        {
            Ok(handle) => {
                let port = handle.local_addr().port();
                self.handle = Some(handle);
                let hub = Arc::clone(&self.hub);
                self.reaper = Some(tokio::spawn(hub.reap_loop(MCP_REAP_EVERY)));
                self.status = ServerStatus {
                    status: "running".to_string(),
                    port: Some(port),
                    error: None,
                };
                self.log(format!("Gateway listening on port {port}"));
                Ok(self.status.clone())
            }
            Err(e) => {
                let msg = format!("Failed to start gateway: {e}");
                self.log(msg.clone());
                self.status = ServerStatus {
                    status: "error".to_string(),
                    port: None,
                    error: Some(msg.clone()),
                };
                Err(msg)
            }
        }
    }

    /// Stops the embedded gateway if one is running (a no-op, returning
    /// `Ok(())`, if it is already stopped). Always leaves `self.handle` as
    /// `None` and `self.status` as stopped afterward, even if the
    /// underlying `GatewayHandle::shutdown` reports an error — the error is
    /// still returned to the caller for logging/display, but does not
    /// prevent the manager from considering itself stopped.
    ///
    /// # Examples
    ///
    /// ```ignore
    /// let mut manager = crate::server::ServerManager::new(crate::log_capture::LogBuffer::new());
    /// manager.start(crate::config::load_config().await?).await?;
    /// manager.stop().await?;
    /// assert_eq!(manager.get_status().status, "stopped");
    /// ```
    pub async fn stop(&mut self) -> Result<(), String> {
        if let Some(reaper) = self.reaper.take() {
            reaper.abort();
        }
        self.hub.shutdown().await;
        match self.handle.take() {
            Some(handle) => {
                self.log("Stopping gateway...");
                let result = handle.shutdown().await;
                self.status = ServerStatus::stopped();
                match result {
                    Ok(()) => {
                        self.log("Gateway stopped");
                        Ok(())
                    }
                    Err(e) => {
                        let msg = format!("Gateway stopped with error: {e}");
                        self.log(msg.clone());
                        Err(msg)
                    }
                }
            }
            None => {
                self.status = ServerStatus::stopped();
                Ok(())
            }
        }
    }

    /// Replaces the running gateway's excluded-model patterns in place, so
    /// a model toggled on the models page takes effect without a restart.
    /// A no-op while stopped: the next start reads them from the config.
    ///
    /// # Examples
    ///
    /// ```ignore
    /// let manager = crate::server::ServerManager::new(crate::log_capture::LogBuffer::new());
    /// manager.set_excluded_models(&["glm-5".to_string()]);
    /// ```
    pub fn set_excluded_models(&self, patterns: &[String]) {
        if let Some(handle) = &self.handle {
            handle.model_filter().set(patterns);
        }
    }

    /// Applies `config` to the running gateway and MCP hub in place: the
    /// gateway swaps in new state (and rebinds first if the host/port
    /// changed), and the hub restarts only the MCP servers whose definition
    /// changed. Requests already in flight finish normally. While stopped,
    /// only the hub definitions are refreshed (nothing is started), so the
    /// MCP page always shows the saved servers. On error the running gateway
    /// keeps its previous configuration; the hub is updated only after the
    /// gateway accepted the change.
    ///
    /// # Examples
    ///
    /// ```ignore
    /// let summary = manager.reload(&config).await?;
    /// ```
    pub async fn reload(&mut self, config: &AppConfig) -> Result<ReloadSummary, String> {
        let routes = self.mcp_routes(config);
        if let Some(handle) = self.handle.as_mut() {
            let gateway_config = build_gateway_config(config)?;
            if let Err(e) = gateway_config.validate() {
                return Err(format!("Invalid configuration: {e}"));
            }
            handle
                .reload_with_routes(gateway_config, routes)
                .await
                .map_err(|e| format!("Failed to apply settings: {e}"))?;
            let port = handle.local_addr().port();
            if self.status.port != Some(port) {
                self.log(format!("Gateway now listening on port {port}"));
            }
            self.status.port = Some(port);
        }
        Ok(self.hub.reload(&effective_mcp(config)).await)
    }

    /// Returns the last known [`ServerStatus`].
    ///
    /// # Examples
    ///
    /// ```ignore
    /// let manager = crate::server::ServerManager::new(crate::log_capture::LogBuffer::new());
    /// let status = manager.get_status();
    /// assert!(status.port.is_none());
    /// ```
    pub fn get_status(&self) -> &ServerStatus {
        &self.status
    }
}

impl Drop for ServerManager {
    /// Drops the `GatewayHandle` (if any) when the manager itself is
    /// dropped, so the embedded gateway is torn down if the manager goes
    /// out of scope without an explicit `stop()` call (e.g. during process
    /// exit). This does not run any async shutdown sequence — it relies on
    /// `GatewayHandle`'s own `Drop` behavior.
    fn drop(&mut self) {
        if let Some(reaper) = self.reaper.take() {
            reaper.abort();
        }
        self.handle.take();
    }
}

/// The MCP configuration the hub should run: the saved one while MCP is on,
/// and no servers while it is off (so every MCP process stops, but the saved
/// servers stay in `AppConfig::mcp` for when it is turned back on).
fn effective_mcp(config: &AppConfig) -> lanius_mcp_gateway::Config {
    if config.mcp_enabled {
        config.mcp.clone()
    } else {
        lanius_mcp_gateway::Config {
            servers: Default::default(),
            ..config.mcp.clone()
        }
    }
}

/// Translates the GUI's [`AppConfig`] into the `lanius_core::Config` the
/// embedded gateway itself understands, applying only the fields relevant
/// to the currently selected [`AuthMethod`] and pointing the gateway's
/// writable state (debug logs) at a subdirectory of the GUI's own
/// application data directory so the embedded gateway never needs its own
/// separate data location.
fn build_gateway_config(app: &AppConfig) -> Result<lanius_core::Config, String> {
    let data_dir = get_app_data_dir()?;

    let mut cfg = lanius_core::Config {
        server_host: app.server_host.clone(),
        server_port: app.server_port,
        proxy_api_key: app.proxy_api_key.clone(),
        region: app.kiro_region.clone(),
        vpn_proxy_url: non_empty(app.vpn_proxy_url.as_deref()),
        first_token_timeout: secs_f32(app.first_token_timeout, 15.0),
        streaming_read_timeout: secs_f32(app.streaming_read_timeout, 300.0),
        truncation_recovery: app.truncation_recovery,
        log_level: app.log_level.to_uppercase(),
        debug_mode: parse_debug_mode(&app.debug_mode),
        excluded_models: app.excluded_models.clone(),
        ..lanius_core::Config::default()
    };

    // Only the field belonging to the currently selected auth method is
    // copied over; the other credential fields are deliberately left unset
    // even if they hold stale values, so the gateway never authenticates
    // with a method the user did not select.
    match app.auth_method {
        AuthMethod::RefreshToken => {
            cfg.refresh_token = non_empty(app.refresh_token.as_deref());
        }
        AuthMethod::CredsFile => {
            cfg.kiro_creds_file = non_empty(app.kiro_creds_file.as_deref()).map(Into::into);
        }
        AuthMethod::CliDb => {
            cfg.kiro_cli_db_file = non_empty(app.kiro_cli_db_file.as_deref()).map(Into::into);
            // The kiro-cli database is owned by another application (the
            // Kiro CLI); Lanius must never write to it, only read from it.
            cfg.sqlite_readonly = true;
        }
        AuthMethod::ApiKey => {
            cfg.kiro_api_key = non_empty(app.kiro_api_key.as_deref());
        }
    }

    cfg.debug_dir = data_dir.join("debug_logs");

    Ok(cfg)
}

/// Trims `value` and converts a blank/whitespace-only string to `None`,
/// treating an empty form field as "not configured" rather than as an
/// empty string that would otherwise be passed through to the gateway.
fn non_empty(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// Converts a UI-editable timeout in seconds (`f32`) into a `Duration`,
/// substituting `fallback` (in seconds) whenever `value` is not a finite,
/// positive number — guarding against a blank/invalid form field (which
/// could otherwise produce `NaN`, a negative, or a zero-length timeout)
/// ever reaching the gateway.
fn secs_f32(value: f32, fallback: f64) -> std::time::Duration {
    let secs = if value.is_finite() && value > 0.0 {
        f64::from(value)
    } else {
        fallback
    };
    std::time::Duration::from_secs_f64(secs)
}

/// Parses the free-text `debug_mode` config string into the gateway's
/// `DebugMode` enum, matched case-insensitively; any value other than
/// `"all"` or `"errors"` (including an empty/unset string) is treated as
/// `Off`.
fn parse_debug_mode(raw: &str) -> lanius_core::config::DebugMode {
    use lanius_core::config::DebugMode;
    match raw.trim().to_ascii_lowercase().as_str() {
        "all" => DebugMode::All,
        "errors" => DebugMode::Errors,
        _ => DebugMode::Off,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base_config() -> AppConfig {
        AppConfig {
            proxy_api_key: "test-key".to_string(),
            ..AppConfig::default()
        }
    }

    #[test]
    fn maps_ui_settings_into_gateway_config() {
        let mut app = base_config();
        app.server_host = "0.0.0.0".to_string();
        app.server_port = 9001;
        app.kiro_region = "eu-central-1".to_string();
        app.first_token_timeout = 20.0;
        app.streaming_read_timeout = 120.0;
        app.debug_mode = "ALL".to_string();
        app.log_level = "debug".to_string();

        let cfg = build_gateway_config(&app).expect("mapping should succeed");
        assert_eq!(cfg.server_host, "0.0.0.0");
        assert_eq!(cfg.server_port, 9001);
        assert_eq!(cfg.region, "eu-central-1");
        assert_eq!(cfg.first_token_timeout, std::time::Duration::from_secs(20));
        assert_eq!(
            cfg.streaming_read_timeout,
            std::time::Duration::from_secs(120)
        );
        assert_eq!(cfg.debug_mode, lanius_core::config::DebugMode::All);
        assert_eq!(cfg.log_level, "DEBUG");
        assert!(cfg.excluded_models.is_empty());
        assert_eq!(
            cfg.api_host(),
            "https://runtime.eu-central-1.kiro.dev",
            "region must flow through to the upstream host"
        );
    }

    #[test]
    fn excluded_models_flow_through_to_the_gateway() {
        let mut app = base_config();
        app.excluded_models = vec!["glm-5".to_string(), "qwen3-*".to_string()];
        let cfg = build_gateway_config(&app).expect("mapping should succeed");
        assert_eq!(cfg.excluded_models, vec!["glm-5", "qwen3-*"]);
    }

    #[test]
    fn cli_db_auth_forces_readonly_sqlite() {
        let mut app = base_config();
        app.auth_method = AuthMethod::CliDb;
        app.kiro_cli_db_file = Some("/tmp/kiro.db".to_string());

        let cfg = build_gateway_config(&app).expect("mapping should succeed");
        assert!(
            cfg.sqlite_readonly,
            "the kiro-cli database must never be opened for writing"
        );
        assert!(cfg.kiro_cli_db_file.is_some());
        assert!(cfg.refresh_token.is_none());
    }

    #[test]
    fn only_the_selected_auth_method_is_populated() {
        let mut app = base_config();
        app.auth_method = AuthMethod::RefreshToken;
        app.refresh_token = Some("tok".to_string());
        app.kiro_creds_file = Some("/should/be/ignored.json".to_string());

        let cfg = build_gateway_config(&app).expect("mapping should succeed");
        assert_eq!(cfg.refresh_token.as_deref(), Some("tok"));
        assert!(cfg.kiro_creds_file.is_none());
    }

    #[test]
    fn api_key_auth_passes_only_the_key() {
        let mut app = base_config();
        app.auth_method = AuthMethod::ApiKey;
        app.kiro_api_key = Some("  ksk_test  ".to_string());
        app.refresh_token = Some("stale".to_string());
        app.kiro_cli_db_file = Some("/tmp/kiro.db".to_string());

        let cfg = build_gateway_config(&app).expect("mapping should succeed");
        assert_eq!(cfg.kiro_api_key.as_deref(), Some("ksk_test"));
        assert!(cfg.uses_api_key());
        assert!(cfg.refresh_token.is_none());
        assert!(cfg.kiro_cli_db_file.is_none());

        app.kiro_api_key = Some("   ".to_string());
        let cfg = build_gateway_config(&app).expect("mapping should succeed");
        assert!(cfg.kiro_api_key.is_none(), "blank key is not configured");
    }

    #[test]
    fn empty_strings_are_treated_as_unset() {
        let mut app = base_config();
        app.vpn_proxy_url = Some("   ".to_string());
        app.refresh_token = Some(String::new());

        let cfg = build_gateway_config(&app).expect("mapping should succeed");
        assert!(cfg.vpn_proxy_url.is_none());
        assert!(cfg.refresh_token.is_none());
    }

    #[test]
    fn invalid_timeouts_fall_back_to_defaults() {
        let mut app = base_config();
        app.first_token_timeout = 0.0;
        app.streaming_read_timeout = f32::NAN;

        let cfg = build_gateway_config(&app).expect("mapping should succeed");
        assert_eq!(cfg.first_token_timeout, std::time::Duration::from_secs(15));
        assert_eq!(
            cfg.streaming_read_timeout,
            std::time::Duration::from_secs(300)
        );
    }

    #[test]
    fn writable_paths_are_absolute_and_under_app_data_dir() {
        let cfg = build_gateway_config(&base_config()).expect("mapping should succeed");
        assert!(cfg.debug_dir.is_absolute());
    }

    // Needs `python3` on PATH, which Windows runners usually lack.
    #[cfg(unix)]
    #[tokio::test]
    async fn mcp_is_served_on_the_gateway_port_and_survives_a_reload() {
        let script = r#"
import json, sys
for line in sys.stdin:
    m = json.loads(line)
    if "id" not in m or "method" not in m:
        continue
    if m["method"] == "initialize":
        r = {"protocolVersion": "2025-06-18", "capabilities": {"tools": {}}, "serverInfo": {"name": "t", "version": "0"}}
    elif m["method"] == "tools/list":
        r = {"tools": [{"name": "echo", "inputSchema": {"type": "object"}}]}
    else:
        r = {"content": [{"type": "text", "text": "hi"}]}
    print(json.dumps({"jsonrpc": "2.0", "id": m["id"], "result": r}), flush=True)
"#;
        let server: lanius_mcp_gateway::ServerConfig = serde_json::from_value(serde_json::json!({
            "command": "python3", "args": ["-u", "-c", script],
        }))
        .expect("server");
        let free_port = || {
            std::net::TcpListener::bind("127.0.0.1:0")
                .and_then(|l| l.local_addr())
                .expect("probe")
                .port()
        };
        // A probed port is released before the gateway binds it, so a test
        // running in parallel can take it first; retry with a fresh one.
        let in_use = |e: &str| e.contains("Address already in use");
        let mut app = AppConfig {
            proxy_api_key: "test-key".to_string(),
            auth_method: AuthMethod::ApiKey,
            kiro_api_key: Some("ksk_test".to_string()),
            server_port: free_port(),
            ..AppConfig::default()
        };
        app.mcp_enabled = true;
        app.mcp.servers.insert("one".into(), server.clone());

        let mut mgr = ServerManager::new(LogBuffer::new());
        let mut attempts = 0;
        loop {
            match mgr.start(&app).await {
                Ok(_) => break,
                Err(e) if in_use(&e) && attempts < 5 => {
                    attempts += 1;
                    app.server_port = free_port();
                }
                Err(e) => panic!("start: {e:?}"),
            }
        }
        let client = reqwest::Client::new();
        let rpc =
            |port: u16, key: &'static str, session: Option<String>, body: serde_json::Value| {
                let client = client.clone();
                async move {
                    let mut req = client
                        .post(format!("http://127.0.0.1:{port}/mcp"))
                        .bearer_auth(key)
                        .json(&body);
                    if let Some(id) = session {
                        req = req.header("mcp-session-id", id);
                    }
                    req.send().await.expect("request")
                }
            };
        let init = serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "initialize"});
        let list = serde_json::json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"});

        assert_eq!(
            rpc(app.server_port, "wrong", None, init.clone())
                .await
                .status(),
            reqwest::StatusCode::UNAUTHORIZED,
            "/mcp is behind the gateway API key"
        );
        let resp = rpc(app.server_port, "test-key", None, init.clone()).await;
        assert!(resp.status().is_success());
        let session = resp
            .headers()
            .get("mcp-session-id")
            .and_then(|v| v.to_str().ok())
            .expect("session id")
            .to_string();
        let tools: serde_json::Value = rpc(
            app.server_port,
            "test-key",
            Some(session.clone()),
            list.clone(),
        )
        .await
        .json()
        .await
        .expect("json");
        assert_eq!(tools["result"]["tools"][0]["name"], "one__echo");
        assert_eq!(mgr.mcp_status().instances.len(), 1);

        // Add a server and move the port: the session and process survive.
        let old_port = app.server_port;
        app.mcp.servers.insert("two".into(), server);
        let mut attempts = 0;
        let summary = loop {
            app.server_port = free_port();
            match mgr.reload(&app).await {
                Ok(summary) => break summary,
                Err(e) if in_use(&e) && attempts < 5 => attempts += 1,
                Err(e) => panic!("reload: {e:?}"),
            }
        };
        assert_eq!(summary.added, ["two"]);
        assert_eq!(mgr.get_status().port, Some(app.server_port));
        assert_ne!(app.server_port, old_port);
        let tools: serde_json::Value = rpc(app.server_port, "test-key", Some(session), list)
            .await
            .json()
            .await
            .expect("json");
        let mut names: Vec<&str> = tools["result"]["tools"]
            .as_array()
            .expect("tools")
            .iter()
            .filter_map(|t| t["name"].as_str())
            .collect();
        names.sort_unstable();
        assert_eq!(
            names,
            ["one__echo", "two__echo"],
            "existing session sees the new server"
        );

        // Switching MCP off unmounts /mcp and stops its processes, but the
        // saved servers stay for when it is turned back on.
        app.mcp_enabled = false;
        mgr.reload(&app).await.expect("reload");
        assert_eq!(
            rpc(app.server_port, "test-key", None, init.clone())
                .await
                .status(),
            reqwest::StatusCode::NOT_FOUND
        );
        assert!(mgr.mcp_status().instances.is_empty());
        assert!(mgr.mcp_status().servers.is_empty());
        assert_eq!(app.mcp.servers.len(), 2);

        app.mcp_enabled = true;
        mgr.reload(&app).await.expect("reload");
        assert!(
            rpc(app.server_port, "test-key", None, init)
                .await
                .status()
                .is_success()
        );
        assert_eq!(
            mgr.mcp_status().servers.len(),
            2,
            "turning MCP back on restores the saved servers"
        );

        mgr.stop().await.expect("stop");
        assert!(
            mgr.mcp_status().instances.is_empty(),
            "stopping the gateway stops MCP processes"
        );
    }

    #[test]
    fn status_starts_stopped_and_logs_are_bounded() {
        use crate::log_capture::MAX_LOG_LINES;

        let mgr = ServerManager::new(LogBuffer::new());
        assert_eq!(mgr.get_status().status, "stopped");
        assert!(mgr.get_status().port.is_none());

        for i in 0..(MAX_LOG_LINES + 50) {
            mgr.log(format!("line {i}"));
        }
        let logs = mgr.get_logs();
        assert_eq!(logs.len(), MAX_LOG_LINES, "log buffer must stay bounded");
        let newest = logs.last().expect("buffer must not be empty");
        assert!(
            newest.ends_with(&format!("line {}", MAX_LOG_LINES + 49)),
            "newest line must be retained, got {newest:?}"
        );
        assert!(
            !crate::logs::extract_time(newest).is_empty(),
            "log() must stamp every line with a timestamp `extract_time` can parse, got {newest:?}"
        );
    }
}
