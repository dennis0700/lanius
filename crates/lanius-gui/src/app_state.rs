//! Shared UI state: the bridge between [`crate::controller::Controller`]
//! (which runs on Tokio worker threads) and the GPUI views (which run on the
//! main thread).
//!
//! The controller mutates [`UiState`] through [`UiHandle::update`], which
//! also sends a wake-up on an unbounded channel. `main.rs` drains that
//! channel on the GPUI foreground executor and asks the main view to copy a
//! fresh snapshot and re-render. No UI-toolkit type crosses the thread
//! boundary.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};

use crate::types::{ConfigForm, LogRow, McpServerForm, McpServerRow, ModelRow, UsageView};

/// Pages reachable from the sidebar.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Page {
    #[default]
    Dashboard,
    Models,
    Mcp,
    Logs,
    Settings,
}

/// Everything the window renders. Fields the controller owns are written
/// only through [`UiHandle::update`]; navigation and selection fields are
/// written by the views so they survive the window being closed to the tray
/// and reopened.
#[derive(Debug, Clone)]
pub struct UiState {
    /// Active translation table (English with the current language overlaid).
    pub tr: Arc<HashMap<String, String>>,
    pub languages: Vec<String>,
    pub language_index: usize,

    pub config_loading: bool,
    pub config_error: String,

    pub is_running: bool,
    pub is_starting: bool,
    pub is_stopping: bool,
    pub is_restarting: bool,
    pub can_start: bool,

    pub models: Vec<ModelRow>,
    pub disabled_models: Vec<ModelRow>,
    pub models_loading: bool,
    pub usage: UsageView,

    pub logs: Vec<LogRow>,
    /// Bumped whenever `logs` is replaced. The log buffer is capped, so its
    /// length alone does not reveal new lines once it is full.
    pub logs_revision: u64,
    pub logs_count_text: String,

    pub example_code: String,
    pub example_code_display: String,
    pub api_flavor: i32,
    pub snippet: i32,

    /// The settings form. The view writes user edits here and the controller
    /// saves each one; the controller replaces it (and bumps `form_revision`)
    /// when it loads or saves config, which tells the view to refill its text
    /// inputs.
    pub form: ConfigForm,
    pub form_revision: u64,
    pub detected_cli_dbs: Vec<String>,
    pub detected_creds_files: Vec<String>,
    /// Why the last settings change could not be saved or applied.
    pub settings_error: String,
    /// The last change was saved but the running gateway could not reload
    /// it, so a restart is offered.
    pub show_restart_prompt: bool,
    /// Why the gateway could not be started.
    pub start_error: String,

    pub mcp_enabled: bool,
    pub mcp_servers: Vec<McpServerRow>,
    pub mcp_sessions_text: String,
    pub mcp_endpoint: String,
    pub mcp_client: i32,
    pub mcp_client_code: String,
    pub mcp_client_code_display: String,
    pub mcp_error: String,
    /// Same ownership rule as `form`/`form_revision`.
    pub mcp_form: McpServerForm,
    pub mcp_form_revision: u64,
    pub mcp_editing: bool,
    pub mcp_form_error: String,
    pub mcp_saving: bool,

    pub update_checking: bool,
    pub update_available: bool,
    pub update_latest_version: String,
    pub update_installing: bool,
    pub update_progress: f32,
    pub update_error: String,

    pub page: Page,
    /// 0 servers, 1 connect a client.
    pub mcp_tab: usize,
}

impl Default for UiState {
    fn default() -> Self {
        Self {
            tr: Arc::default(),
            languages: Vec::new(),
            language_index: 0,
            config_loading: true,
            config_error: String::new(),
            is_running: false,
            is_starting: false,
            is_stopping: false,
            is_restarting: false,
            can_start: false,
            models: Vec::new(),
            disabled_models: Vec::new(),
            models_loading: false,
            usage: UsageView::default(),
            logs: Vec::new(),
            logs_revision: 0,
            logs_count_text: String::new(),
            example_code: String::new(),
            example_code_display: String::new(),
            api_flavor: 0,
            snippet: 0,
            form: ConfigForm::default(),
            form_revision: 0,
            detected_cli_dbs: Vec::new(),
            detected_creds_files: Vec::new(),
            settings_error: String::new(),
            show_restart_prompt: false,
            start_error: String::new(),
            mcp_enabled: false,
            mcp_servers: Vec::new(),
            mcp_sessions_text: String::new(),
            mcp_endpoint: String::new(),
            mcp_client: 0,
            mcp_client_code: String::new(),
            mcp_client_code_display: String::new(),
            mcp_error: String::new(),
            mcp_form: McpServerForm::default(),
            mcp_form_revision: 0,
            mcp_editing: false,
            mcp_form_error: String::new(),
            mcp_saving: false,
            update_checking: false,
            update_available: false,
            update_latest_version: String::new(),
            update_installing: false,
            update_progress: 0.0,
            update_error: String::new(),
            page: Page::Dashboard,
            mcp_tab: 0,
        }
    }
}

impl Page {
    /// Stable identifier, used for element ids.
    pub fn id(self) -> &'static str {
        match self {
            Page::Dashboard => "dashboard",
            Page::Models => "models",
            Page::Mcp => "mcp",
            Page::Logs => "logs",
            Page::Settings => "settings",
        }
    }
}

impl UiState {
    /// Translated string for `key`, or the key itself when it is missing so
    /// a gap is visible instead of blank.
    pub fn t(&self, key: &str) -> String {
        self.tr.get(key).cloned().unwrap_or_else(|| key.to_string())
    }

    /// Whether a start or stop is in flight.
    pub fn busy(&self) -> bool {
        self.is_starting || self.is_stopping
    }
}

/// Cloneable, thread-safe handle to the shared [`UiState`].
#[derive(Clone)]
pub struct UiHandle {
    state: Arc<Mutex<UiState>>,
    changed: UnboundedSender<()>,
}

impl UiHandle {
    /// Creates the shared state and the receiver the GPUI side listens on
    /// for change notifications.
    pub fn new() -> (Self, UnboundedReceiver<()>) {
        let (changed, receiver) = unbounded();
        let handle = Self {
            state: Arc::new(Mutex::new(UiState::default())),
            changed,
        };
        (handle, receiver)
    }

    /// Mutates the state and wakes the UI. Safe to call from any thread.
    pub fn update(&self, f: impl FnOnce(&mut UiState)) {
        self.update_if(|state| {
            f(state);
            true
        });
    }

    /// Mutates the state and wakes the UI only when `f` reports a change,
    /// for periodic polls that usually find nothing new.
    pub fn update_if(&self, f: impl FnOnce(&mut UiState) -> bool) {
        let changed = match self.state.lock() {
            Ok(mut state) => f(&mut state),
            Err(_) => false,
        };
        if changed {
            let _ = self.changed.unbounded_send(());
        }
    }

    /// Reads part of the state without copying all of it.
    pub fn read<R>(&self, f: impl FnOnce(&UiState) -> R) -> R {
        match self.state.lock() {
            Ok(state) => f(&state),
            Err(_) => f(&UiState::default()),
        }
    }

    /// A copy of the current state, taken by the view before rendering.
    pub fn snapshot(&self) -> UiState {
        self.state
            .lock()
            .map(|state| state.clone())
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn update_mutates_and_notifies() {
        let (ui, mut changes) = UiHandle::new();
        ui.update(|s| s.is_running = true);
        assert!(ui.snapshot().is_running);
        assert!(changes.try_recv().is_ok());
    }

    #[test]
    fn update_if_skips_the_wake_up_when_nothing_changed() {
        let (ui, mut changes) = UiHandle::new();
        ui.update_if(|_| false);
        assert!(changes.try_recv().is_err());
        ui.update_if(|s| {
            s.is_running = true;
            true
        });
        assert!(changes.try_recv().is_ok());
    }

    #[test]
    fn missing_translation_falls_back_to_the_key() {
        let mut state = UiState::default();
        assert_eq!(state.t("dashboard"), "dashboard");
        state.tr = Arc::new(HashMap::from([("dashboard".into(), "Dashboard".into())]));
        assert_eq!(state.t("dashboard"), "Dashboard");
    }
}
