//! Plain data rows and forms shown by the UI.
//!
//! `ui_state.rs` and `mcp.rs` build these from domain types, the controller
//! publishes them through [`crate::app_state::UiHandle`], and the views in
//! `ui/` render them. They carry no UI-toolkit types, so every conversion can
//! be unit-tested without a window.

/// The editable settings form, mirroring the user-facing subset of
/// [`crate::config::AppConfig`].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ConfigForm {
    pub auth_method: String,
    pub refresh_token: String,
    pub creds_file: String,
    pub cli_db_file: String,
    pub kiro_api_key: String,
    pub proxy_api_key: String,
    pub lan_access: bool,
    pub server_port: String,
    pub auto_launch: bool,
    pub auto_start_server: bool,
    pub auto_check_updates: bool,
    pub log_level: String,
    pub mcp_enabled: bool,
}

/// One processed log line: `HH:MM:SS` gutter text and the message.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LogRow {
    pub time: String,
    pub text: String,
}

/// The dashboard's usage/credit card.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct UsageView {
    pub loaded: bool,
    pub loading: bool,
    pub error: String,
    pub plan: String,
    pub percent: i32,
    pub used_text: String,
    pub limit_text: String,
    pub reset_date: String,
    pub has_quota: bool,
    pub has_overage: bool,
    pub overage_enabled: bool,
}

/// One row of the models page.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ModelRow {
    pub id: String,
    pub rate_text: String,
    pub description: String,
    pub supports_thinking: bool,
    pub excluded: bool,
}

/// The MCP server add/edit form. Multi-value fields hold one entry per line.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct McpServerForm {
    pub original_name: String,
    pub name: String,
    pub kind: String,
    pub enabled: bool,
    pub command: String,
    pub args: String,
    pub env: String,
    pub cwd: String,
    pub url: String,
    pub transport: String,
    pub headers: String,
    pub scope: String,
    pub idle_timeout: String,
    pub cache_lists: bool,
}

/// One row of the MCP servers list.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct McpServerRow {
    pub name: String,
    pub transport: String,
    pub scope: String,
    pub target: String,
    pub enabled: bool,
    pub runtime: String,
    pub running: bool,
}
