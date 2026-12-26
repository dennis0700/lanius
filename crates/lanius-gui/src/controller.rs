//! Core business-logic controller: the single object that wires UI state,
//! the embedded gateway, i18n, the tray, and background maintenance tasks
//! together.
//!
//! [`Controller`] is the hub of the GUI's architecture. `main.rs` creates
//! exactly one instance (wrapped in `Arc`, since it's shared across every
//! UI event handler and every spawned background task) and the views in
//! `ui/` and the tray forward each user action to a corresponding async
//! method here.
//! From this module's perspective:
//! - `server.rs`'s [`ServerManager`] is the embedded gateway's lifecycle,
//!   owned behind `self.server: Mutex<ServerManager>`.
//! - `config.rs` is the persisted settings this controller reads/writes.
//! - `api.rs` is how it talks to the *running* gateway's own HTTP API
//!   (usage, models, health) once started.
//! - `process.rs` is how it detects/resolves port conflicts before
//!   (re)starting the gateway.
//! - `i18n.rs` supplies the translated strings pushed both to the UI's
//!   translation table and to the tray menu.
//! - `tray.rs` is driven indirectly: this module never touches a `Tray`
//!   directly (it doesn't live on this thread) and instead stages updates
//!   into `self.tray: Arc<StdMutex<TrayShared>>`, which `main.rs`'s
//!   `pump_tray` task drains and applies.
//! - `ui_state.rs` converts between this module's domain types
//!   ([`AppConfig`], [`UsageSummary`], processed log lines) and the UI's
//!   row/form types in `types.rs`.
//!
//! Every public async method here is meant to be spawned as its own Tokio
//! task from a UI event handler (see `ui/app.rs`) — none of them assume they
//! run on any particular thread. All UI mutation goes through
//! [`Controller::with_ui`], which writes the shared [`UiState`] and wakes
//! the GPUI main thread to re-render.

use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use tokio::sync::Mutex;

use crate::api::{self, UsageSummary};
use crate::app_state::{UiHandle, UiState};
use crate::config::{self, AppConfig};
use crate::examples::{self, ApiFlavor, Snippet};
use crate::i18n::Translations;
use crate::log_capture::LogBuffer;
use crate::logs;
use crate::mcp;
use crate::process;
use crate::server::ServerManager;
use crate::tray::{TrayCommand, TrayLabels};
use crate::types::{ConfigForm, McpServerForm, ModelRow};
use crate::ui_state::{self, usage_placeholder};
use crate::updater::{self, AvailableUpdate};

/// How often the background task in [`Controller::bootstrap`] re-checks
/// GitHub for a newer release while `auto_check_updates` is enabled.
const UPDATE_CHECK_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);
/// How long [`Controller::bootstrap`] waits before the very first automatic
/// update check, so it doesn't compete with startup work (config load,
/// gateway auto-start, initial usage/model fetch) for the network/CPU.
const UPDATE_CHECK_STARTUP_DELAY: Duration = Duration::from_secs(20);

/// Tray updates staged by [`Controller`] for `main.rs`'s `pump_tray` task to
/// apply, since the actual `tray::Tray` handle lives on the main/event-loop
/// thread and cannot be touched directly from here. Each `Option`/`bool`
/// field is a one-shot request: `pump_tray` takes the value (via
/// `Option::take`/`std::mem::take`) when it applies it, leaving it cleared
/// until the next update.
#[derive(Default)]
pub struct TrayShared {
    pub usage_text: Option<String>,
    pub running: Option<bool>,
    pub labels: Option<[String; 6]>,
    pub show_window: bool,
    pub hide_window: bool,
    pub quit: bool,
}

/// Which server operation is currently in flight, used to suppress
/// [`Controller::apply_running`] updates from the periodic status-poll loop
/// while a manual start/stop is already driving that same UI state, to
/// avoid the two racing and flickering the UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pending {
    Start,
    Stop,
}

/// All mutable controller state that isn't otherwise owned by a
/// sub-component (`ServerManager`, `Translations`, the tray staging area).
/// Guarded by a single async `Mutex` since it's read and written from many
/// different async methods, often across `.await` points.
#[derive(Default)]
struct State {
    config: AppConfig,
    config_writable: bool,
    form_published: bool,
    pending: Option<Pending>,
    api_flavor: i32,
    snippet: i32,
    last_log_signature: Option<(usize, String)>,
    usage: Option<UsageSummary>,
    update: UpdateState,
    mcp_client: i32,
    /// Signature of the last MCP list pushed to the UI, to skip no-op updates.
    last_mcp_signature: Option<String>,
}

/// In-memory (never persisted) state for the self-update flow: the last
/// release found to be newer than the running app (if any), plus
/// checking/installing progress flags. `AppConfig::auto_check_updates` is
/// the only *persisted* piece of update-related state — this struct is
/// everything else.
#[derive(Default)]
struct UpdateState {
    available: Option<AvailableUpdate>,
    checking: bool,
    installing: bool,
    progress: f32,
    error: Option<String>,
}

/// The GUI's central controller: owns the embedded gateway, current
/// configuration, active translations, and the tray's staged update queue,
/// and exposes one async method per user-facing action or background
/// maintenance task.
pub struct Controller {
    ui: UiHandle,
    server: Mutex<ServerManager>,
    state: Mutex<State>,
    translations: StdMutex<Translations>,
    pub tray: Arc<StdMutex<TrayShared>>,
    /// Serializes settings saves so two quick edits cannot write out of order.
    saving: Mutex<()>,
}

impl Controller {
    /// Constructs a new controller writing to the shared `ui` state, with
    /// the initial `translations` table and the `logs` buffer the embedded
    /// gateway will write its own status lines into once started.
    ///
    /// # Examples
    ///
    /// ```ignore
    /// use crate::{app_state::UiHandle, controller::Controller, i18n::Translations, log_capture::LogBuffer};
    /// let (ui, _changes) = UiHandle::new();
    /// let controller = Controller::new(ui, Translations::load(), LogBuffer::new());
    /// ```
    pub fn new(ui: UiHandle, translations: Translations, logs: LogBuffer) -> Arc<Self> {
        Arc::new(Self {
            ui,
            server: Mutex::new(ServerManager::new(logs)),
            state: Mutex::new(State::default()),
            translations: StdMutex::new(translations),
            tray: Arc::new(StdMutex::new(TrayShared::default())),
            saving: Mutex::new(()),
        })
    }

    /// Applies `f` to the shared UI state and wakes the window to
    /// re-render. This is the *only* way any `Controller` method should
    /// touch UI state; it is safe to call from any thread.
    fn with_ui(&self, f: impl FnOnce(&mut UiState)) {
        self.ui.update(f);
    }

    /// Looks up a single translated string by key in the active language
    /// (see [`Translations::get`]), falling back to the raw key if the
    /// translations lock is poisoned.
    fn t(&self, key: &str) -> String {
        self.translations
            .lock()
            .map(|tr| tr.get(key).to_string())
            .unwrap_or_else(|_| key.to_string())
    }

    /// Looks up and formats a translated string with `{placeholder}`
    /// substitutions (see [`Translations::format`]), falling back to the
    /// raw key if the translations lock is poisoned.
    fn tf(&self, key: &str, args: &[(&str, &str)]) -> String {
        self.translations
            .lock()
            .map(|tr| tr.format(key, args))
            .unwrap_or_else(|_| key.to_string())
    }

    /// Applies `f` to the shared tray-update staging area, silently doing
    /// nothing if the tray mutex is poisoned (a poisoned tray mutex should
    /// not be able to bring down the rest of the app).
    fn queue_tray<F: FnOnce(&mut TrayShared)>(&self, f: F) {
        if let Ok(mut tray) = self.tray.lock() {
            f(&mut tray);
        }
    }

    /// Stages a fresh set of localized tray menu labels for `main.rs`'s
    /// `pump_tray` task to apply on its next tick. Called after bootstrap and
    /// after every language change.
    fn push_tray_labels(&self) {
        let labels = [
            self.t("startServer"),
            self.t("stopServer"),
            self.t("restartServer"),
            self.t("trayShowWindow"),
            self.t("trayHideWindow"),
            self.t("trayQuit"),
        ];
        self.queue_tray(|tray| tray.labels = Some(labels));
    }

    /// Returns the current set of localized tray menu labels, used by
    /// `main.rs` when first constructing the tray icon (before any queued
    /// update exists to pull labels from).
    ///
    /// # Examples
    ///
    /// ```ignore
    /// let labels = controller.tray_labels();
    /// let tray = crate::tray::Tray::new(&Controller::tray_labels_ref(&labels))?;
    /// ```
    pub fn tray_labels(&self) -> [String; 6] {
        [
            self.t("startServer"),
            self.t("stopServer"),
            self.t("restartServer"),
            self.t("trayShowWindow"),
            self.t("trayHideWindow"),
            self.t("trayQuit"),
        ]
    }

    /// Borrows a fixed `[String; 6]` label array (as produced by
    /// [`tray_labels`](Self::tray_labels) or the staged `TrayShared::labels`)
    /// as a [`TrayLabels`] struct `tray.rs`'s API expects, in the fixed
    /// start/stop/restart/show/hide/quit order both sides agree on.
    ///
    /// # Examples
    ///
    /// ```ignore
    /// let labels: [String; 6] = controller.tray_labels();
    /// let refs = crate::controller::Controller::tray_labels_ref(&labels);
    /// assert_eq!(refs.start, labels[0]);
    /// ```
    pub fn tray_labels_ref<'a>(labels: &'a [String; 6]) -> TrayLabels<'a> {
        TrayLabels {
            start: &labels[0],
            stop: &labels[1],
            restart: &labels[2],
            show: &labels[3],
            hide: &labels[4],
            quit: &labels[5],
        }
    }

    async fn current_config(&self) -> AppConfig {
        self.state.lock().await.config.clone()
    }

    async fn form_published(&self) -> bool {
        self.state.lock().await.form_published
    }

    async fn config_writable(&self) -> bool {
        self.state.lock().await.config_writable
    }

    async fn is_running(&self) -> bool {
        self.server.lock().await.get_status().status == "running"
    }

    fn set_start_error(&self, message: String) {
        self.with_ui(move |ui| ui.start_error = message);
    }

    /// Runs once at application startup: loads persisted config (or falls
    /// back to defaults if it's missing or unreadable), fills in any
    /// still-missing required fields (client id, API key, auto-discovered
    /// credentials) via [`config::ensure_defaults`], detects/applies the
    /// initial language, persists the config back if anything changed
    /// during that process, applies the auto-launch setting, publishes the
    /// loaded config to the UI, optionally auto-starts the gateway, and
    /// finally spawns two long-running background tasks (periodic
    /// usage/model refresh, and log/status polling) that continue running
    /// for the rest of the process's life.
    ///
    /// This performs filesystem I/O (`config::load_config`,
    /// `config::save_config`), spawns further Tokio tasks, and may start
    /// the embedded gateway (with its own network/process side effects) —
    /// it is meant to be called exactly once, spawned from `main.rs`
    /// immediately after `Controller::new`.
    ///
    /// # Examples
    ///
    /// ```ignore
    /// let controller = crate::controller::Controller::new(ui, translations, log_buffer);
    /// let c = std::sync::Arc::clone(&controller);
    /// tokio::spawn(async move { c.bootstrap().await });
    /// ```
    pub async fn bootstrap(self: &Arc<Self>) {
        let (mut config, config_readable) = match config::load_config().await {
            Ok(config) => (config, true),
            Err(e) => {
                // A corrupt config file must not be silently replaced with
                // defaults and then overwritten on save — that would erase
                // the user's real settings. Fall back to an in-memory
                // default for this session, but remember `config_readable =
                // false` so nothing gets persisted until the user fixes it.
                tracing::error!("failed to load config, not overwriting it: {e}");
                self.with_ui(move |ui| ui.config_error = e);
                (AppConfig::default(), false)
            }
        };

        let mut needs_save = config::ensure_defaults(&mut config) && config_readable;

        if config.language.as_deref().is_none_or(str::is_empty) {
            config.language = Some(crate::i18n::detect_system_language().to_string());
            needs_save = config_readable;
        }
        if let Ok(mut tr) = self.translations.lock() {
            tr.set_language(config.language.as_deref().unwrap_or_default());
        }
        crate::log_capture::apply_log_level(&config.log_level);

        if needs_save && let Err(e) = config::save_config(&config).await {
            tracing::warn!("failed to persist initialized config: {e}");
        }

        if let Err(e) = crate::autostart::apply(config.auto_launch) {
            tracing::warn!("auto-launch apply failed (non-fatal): {e}");
        }

        let scan = config::scan_all_credentials().unwrap_or_default();

        {
            let mut state = self.state.lock().await;
            state.config = config.clone();
            state.form_published = true;
            state.config_writable = config_readable;
        }

        self.refresh_translations();
        self.push_tray_labels();
        self.publish_config(&config, &scan.cli_dbs, &scan.creds_files);
        self.refresh_example().await;

        self.with_ui(|ui| ui.config_loading = false);
        if let Err(e) = self.apply_to_running(&config).await {
            tracing::warn!("could not load MCP servers: {e}");
        }
        self.refresh_mcp().await;

        if config.auto_start_server {
            if config.has_credentials() {
                self.start_server().await;
            } else {
                tracing::warn!("auto-start skipped: no credentials configured");
            }
        }

        // Periodic usage/model refresh, only while the gateway is actually
        // running (there is nothing to refresh otherwise).
        let this = Arc::clone(self);
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(Duration::from_secs(10 * 60));
            ticker.tick().await;
            loop {
                ticker.tick().await;
                if this.is_running().await {
                    this.refresh_usage(false).await;
                    this.refresh_models().await;
                }
            }
        });

        // Log/status poll loop: the UI has no push notification path for
        // gateway log lines or status transitions, so this ticks once per
        // second for the lifetime of the process to pick up changes.
        let this = Arc::clone(self);
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(Duration::from_millis(1000));
            loop {
                ticker.tick().await;
                this.poll_logs_and_status().await;
            }
        });

        // Periodic self-update check, gated on `auto_check_updates` (the
        // config is re-read every tick, so toggling the setting takes
        // effect on the very next check rather than only after a restart).
        // The first check is delayed (see `UPDATE_CHECK_STARTUP_DELAY`)
        // rather than running immediately, so it doesn't compete with
        // startup work for the network; failures are logged and otherwise
        // silent, since an update check is a convenience, not something
        // that should ever interrupt the user.
        let this = Arc::clone(self);
        tokio::spawn(async move {
            tokio::time::sleep(UPDATE_CHECK_STARTUP_DELAY).await;
            loop {
                if this.current_config().await.auto_check_updates {
                    this.check_for_updates().await;
                }
                tokio::time::sleep(UPDATE_CHECK_INTERVAL).await;
            }
        });
    }

    /// Publishes the active language's translation table and the
    /// language-picker options, called after bootstrap and after every
    /// language change. Does nothing if the translations lock is poisoned.
    fn refresh_translations(&self) {
        let (labels, index, table) = match self.translations.lock() {
            Ok(tr) => (
                crate::i18n::LANGUAGES
                    .iter()
                    .map(|(_, label)| label.to_string())
                    .collect::<Vec<_>>(),
                tr.current_index(),
                tr.snapshot(),
            ),
            Err(_) => return,
        };

        self.with_ui(move |ui| {
            ui.languages = labels;
            ui.language_index = index;
            ui.tr = Arc::new(table);
        });
    }

    /// Pushes `config` into the settings form and related UI state
    /// (whether the gateway can be started at all, the "unsaved changes"
    /// flag, and the auto-detected credential file/database lists for the
    /// settings UI's suggestions).
    fn publish_config(&self, config: &AppConfig, cli_dbs: &[String], creds_files: &[String]) {
        let form = ui_state::form_from_config(config);
        let can_start = !config.proxy_api_key.is_empty();
        let cli_dbs = cli_dbs.to_vec();
        let creds_files = creds_files.to_vec();

        let mcp_enabled = config.mcp_enabled;
        self.with_ui(move |ui| {
            ui.form = form;
            ui.form_revision += 1;
            ui.can_start = can_start;
            ui.mcp_enabled = mcp_enabled;
            ui.detected_cli_dbs = cli_dbs;
            ui.detected_creds_files = creds_files;
        });
    }

    /// Starts the embedded gateway using the current configuration.
    ///
    /// Aborts early with a translated error if no credentials are
    /// configured. Before attempting to bind, calls
    /// [`cleanup_stale_occupier_before_start`](Self::cleanup_stale_occupier_before_start)
    /// to proactively reclaim the configured port from a stale Lanius
    /// process (e.g. left over from a crash), since otherwise a perfectly
    /// valid restart could fail on a port the previous instance never
    /// released. If the initial start attempt still fails, tries one more
    /// automatic recovery pass via
    /// [`try_auto_recover_start`](Self::try_auto_recover_start) before
    /// giving up and surfacing the error to the UI.
    ///
    /// # Examples
    ///
    /// ```ignore
    /// let c = std::sync::Arc::clone(&controller);
    /// tokio::spawn(async move { c.start_server().await });
    /// ```
    pub async fn start_server(self: &Arc<Self>) {
        let config = self.current_config().await;

        if !config.has_credentials() {
            let message = self.t("startServerFailed");
            self.set_start_error(message);
            return;
        }
        if config.has_multiple_api_keys() {
            let message = self.t("multipleApiKeysNotSupported");
            self.set_start_error(message);
            return;
        }

        {
            self.state.lock().await.pending = Some(Pending::Start);
        }
        self.with_ui(|ui| {
            ui.is_starting = true;
            ui.start_error = String::new();
        });

        self.cleanup_stale_occupier_before_start(&config).await;

        let start_result = {
            let mut server = self.server.lock().await;
            server.start(&config).await
        };

        match start_result {
            Ok(_) => {
                self.finish_pending(true).await;
                self.after_start().await;
            }
            Err(e) => {
                tracing::error!("failed to start gateway: {e}");
                if self.try_auto_recover_start(&config).await {
                    self.finish_pending(true).await;
                    self.after_start().await;
                } else {
                    self.finish_pending(false).await;
                    self.set_start_error(e);
                }
            }
        }
    }

    /// Common post-start work shared by the direct-success and
    /// auto-recovered-success paths in [`start_server`](Self::start_server):
    /// if the gateway ends up actually running, kicks off an initial usage
    /// and model list refresh.
    ///
    /// The embedded gateway seeds its model cache with a built-in fallback
    /// list (no credit-rate/description metadata) and only replaces it with
    /// the live Kiro catalog via a background task that `spawn` does not
    /// wait on — see `lanius_core::server::AppState::initialize`. So this
    /// immediate refresh can race that background fetch and show the
    /// fallback list; a second, delayed refresh (see
    /// [`refresh_models_delayed`](Self::refresh_models_delayed)) is queued
    /// to pick up the live catalog once that fetch has had time to finish,
    /// without the user needing to click refresh manually.
    async fn after_start(self: &Arc<Self>) {
        let running = self.is_running().await;
        self.apply_running(running);
        if running {
            self.refresh_usage(true).await;
            self.refresh_models().await;
            self.refresh_models_delayed(Duration::from_secs(3));
        }
    }

    /// Spawns a background task that waits `delay` then runs
    /// [`refresh_models`](Self::refresh_models) once more, to pick up the
    /// live model catalog once the gateway's background fetch (see
    /// [`after_start`](Self::after_start)) has finished. Fire-and-forget:
    /// callers do not await this.
    fn refresh_models_delayed(self: &Arc<Self>, delay: Duration) {
        let this = Arc::clone(self);
        tokio::spawn(async move {
            tokio::time::sleep(delay).await;
            this.refresh_models().await;
        });
    }

    /// Stops the embedded gateway (a no-op if it isn't running) and clears
    /// runtime-only UI state (model list, usage card) that no longer
    /// applies once the gateway is down.
    ///
    /// # Examples
    ///
    /// ```ignore
    /// let c = std::sync::Arc::clone(&controller);
    /// tokio::spawn(async move { c.stop_server().await });
    /// ```
    pub async fn stop_server(self: &Arc<Self>) {
        {
            self.state.lock().await.pending = Some(Pending::Stop);
        }
        self.with_ui(|ui| ui.is_stopping = true);

        let result = {
            let mut server = self.server.lock().await;
            server.stop().await
        };
        if let Err(e) = result {
            tracing::warn!("gateway stop reported an error: {e}");
        }

        self.finish_pending(false).await;
        self.clear_runtime_data();
    }

    /// Stops then restarts the gateway with a short pause in between (to
    /// give the OS a chance to actually release the port before rebinding
    /// it), used both by the manual "Restart" action and after saving
    /// configuration changes that require a restart to take effect.
    ///
    /// # Examples
    ///
    /// ```ignore
    /// let c = std::sync::Arc::clone(&controller);
    /// tokio::spawn(async move { c.restart_server().await });
    /// ```
    pub async fn restart_server(self: &Arc<Self>) {
        self.with_ui(|ui| ui.is_restarting = true);

        self.stop_server().await;
        tokio::time::sleep(Duration::from_millis(500)).await;
        self.start_server().await;

        self.with_ui(|ui| ui.is_restarting = false);
    }

    /// Clears the [`Pending`] start/stop marker and syncs the UI's
    /// running/starting/stopping flags to `running`, called once a
    /// start/stop attempt has fully resolved (success or failure).
    async fn finish_pending(&self, running: bool) {
        self.state.lock().await.pending = None;
        self.apply_running(running);
    }

    /// Pushes `running` into both the tray (via the staging queue) and the
    /// UI's running/starting/stopping flags. Called from every path
    /// that determines a definitive running state — after a start/stop
    /// completes, and from the periodic status-poll loop when no
    /// start/stop is currently pending.
    fn apply_running(&self, running: bool) {
        self.queue_tray(|tray| tray.running = Some(running));
        // Called every second by the status poll; only wake the UI when the
        // state actually differs.
        self.ui.update_if(move |ui| {
            let changed = ui.is_running != running || ui.is_starting || ui.is_stopping;
            ui.is_running = running;
            ui.is_starting = false;
            ui.is_stopping = false;
            changed
        });
    }

    /// Resets the model list and usage card (and the tray's credit label)
    /// after the gateway stops, since those figures no longer reflect a
    /// live server.
    fn clear_runtime_data(&self) {
        self.queue_tray(|tray| tray.usage_text = Some("Credit: --".to_string()));
        self.with_ui(|ui| {
            ui.models = Vec::new();
            ui.disabled_models = Vec::new();
            ui.usage = usage_placeholder(false, "");
        });
    }

    /// Looks up whoever currently occupies `port` and, if found, attempts
    /// to terminate it *without* requiring user confirmation
    /// (`terminate_process(..., force: false)`, i.e. it only succeeds if
    /// `process::is_self_owned_process` recognizes the occupier as a
    /// Lanius process). Returns whether a stale process was actually
    /// killed. Never prompts the user, so it can only reclaim a port from
    /// Lanius's own leftover processes, never from an arbitrary unrelated
    /// one.
    async fn kill_occupier_if_any(&self, port: u16) -> bool {
        match process::get_port_occupier(port) {
            Ok(Some(occupier)) => {
                tracing::info!(
                    "port {port} occupied by {} (PID {}), attempting terminate",
                    occupier.process_name,
                    occupier.pid
                );
                match process::terminate_process(occupier.pid, false) {
                    Ok(()) => {
                        tokio::time::sleep(Duration::from_millis(600)).await;
                        true
                    }
                    Err(e) => {
                        tracing::warn!("could not reclaim port: {e}");
                        false
                    }
                }
            }
            Ok(None) => false,
            Err(e) => {
                tracing::warn!("port lookup failed: {e}");
                false
            }
        }
    }

    /// Proactively tries to reclaim `config.server_port` from a stale
    /// Lanius process *before* the first bind attempt, called at the top of
    /// [`start_server`](Self::start_server). Since terminating a process is
    /// not instantaneous, this retries the kill-and-wait once more if the
    /// first attempt actually killed something, to reduce the odds the port
    /// is still held when the subsequent bind attempt runs.
    async fn cleanup_stale_occupier_before_start(&self, config: &AppConfig) {
        if self.kill_occupier_if_any(config.server_port).await {
            tokio::time::sleep(Duration::from_millis(200)).await;
            self.kill_occupier_if_any(config.server_port).await;
        }
    }

    /// Fallback recovery path invoked from
    /// [`start_server`](Self::start_server) when the *first* bind attempt
    /// already failed (as opposed to
    /// [`cleanup_stale_occupier_before_start`](Self::cleanup_stale_occupier_before_start),
    /// which runs proactively before that first attempt). Only proceeds if
    /// the port's occupier is recognized as self-owned (if it's some
    /// unrelated process, this refuses and returns `false` immediately,
    /// leaving the original bind error to be shown to the user). On
    /// success, stops any partially-started gateway, waits briefly,
    /// retries start, and waits for the gateway to report healthy before
    /// returning `true`.
    async fn try_auto_recover_start(self: &Arc<Self>, config: &AppConfig) -> bool {
        if !self.kill_occupier_if_any(config.server_port).await {
            tracing::warn!("start failed and the port holder is not ours");
            return false;
        }
        {
            let mut server = self.server.lock().await;
            let _ = server.stop().await;
        }
        tokio::time::sleep(Duration::from_millis(400)).await;
        let started = {
            let mut server = self.server.lock().await;
            server.start(config).await.is_ok()
        };
        if !started {
            return false;
        }
        api::wait_for_health(
            config.probe_host(),
            config.server_port,
            Duration::from_secs(20),
        )
        .await
    }

    /// Saves an edit from the settings page and applies it to the running
    /// gateway, so every setting takes effect as soon as it is changed.
    ///
    /// Saves are serialized, and a save for a form the user has already
    /// edited again is skipped (the newer edit follows). The form shown in
    /// the UI is not rewritten on success, so typing in a text field is never
    /// interrupted. If the gateway cannot hot-reload the change, a restart is
    /// offered instead. Ignored until the initial config load has published a
    /// baseline form.
    ///
    /// # Examples
    ///
    /// ```ignore
    /// let form = ui.snapshot().form;
    /// let c = std::sync::Arc::clone(&controller);
    /// tokio::spawn(async move { c.apply_settings(form).await });
    /// ```
    pub async fn apply_settings(self: &Arc<Self>, form: ConfigForm) {
        if !self.form_published().await {
            tracing::warn!("ignoring settings change: configuration has not finished loading");
            return;
        }
        let _saving = self.saving.lock().await;
        if self.ui.read(|ui| ui.form != form) {
            return;
        }

        let base = self.current_config().await;
        let updated = ui_state::apply_form(&base, &form);
        if updated == base {
            // Back to the saved values: an earlier rejection no longer applies.
            self.ui
                .update_if(|ui| !std::mem::take(&mut ui.settings_error).is_empty());
            return;
        }
        if updated.has_multiple_api_keys() {
            let message = self.t("multipleApiKeysNotSupported");
            self.with_ui(move |ui| ui.settings_error = message);
            return;
        }

        if updated.auto_launch != base.auto_launch
            && let Err(e) = crate::autostart::apply(updated.auto_launch)
        {
            tracing::warn!("auto-launch apply failed: {e}");
        }

        if let Err(e) = config::save_config(&updated).await {
            let message = if e.is_empty() {
                self.t("saveFailed")
            } else {
                e
            };
            self.with_ui(move |ui| ui.settings_error = message);
            return;
        }

        crate::log_capture::apply_log_level(&updated.log_level);
        {
            let mut state = self.state.lock().await;
            state.config = updated.clone();
            state.config_writable = true;
        }
        let apply_error = self
            .apply_to_running(&updated)
            .await
            .err()
            .map(|e| format!("{}: {e}", self.t("applyFailed")));
        let can_start = !updated.proxy_api_key.is_empty();
        let mcp_enabled = updated.mcp_enabled;
        self.with_ui(move |ui| {
            ui.can_start = can_start;
            ui.mcp_enabled = mcp_enabled;
            ui.show_restart_prompt = apply_error.is_some();
            ui.settings_error = apply_error.unwrap_or_default();
        });
        self.refresh_example().await;
        self.refresh_mcp().await;
    }

    /// Regenerates both the real and display (masked-key) versions of the
    /// currently selected API example snippet from the latest config, and
    /// pushes both into the UI. Called after bootstrap, after every
    /// config save, and whenever the selected flavor/snippet tab changes.
    ///
    /// # Examples
    ///
    /// ```ignore
    /// controller.refresh_example().await;
    /// ```
    pub async fn refresh_example(&self) {
        let (code, display) = {
            let state = self.state.lock().await;
            let config = &state.config;
            let flavor = ApiFlavor::from_index(state.api_flavor);
            let snippet = Snippet::from_index(state.snippet);
            let code = examples::render(
                flavor,
                snippet,
                &config.server_host,
                config.server_port,
                &config.proxy_api_key,
            );
            let masked_key = examples::mask_key(&config.proxy_api_key);
            let display = examples::render(
                flavor,
                snippet,
                &config.server_host,
                config.server_port,
                &masked_key,
            );
            (code, display)
        };
        self.with_ui(move |ui| {
            ui.example_code = code;
            ui.example_code_display = display;
        });
        self.refresh_mcp_snippet().await;
    }

    /// Records the user's chosen API-flavor/snippet-language tab and
    /// regenerates the displayed example accordingly.
    ///
    /// # Examples
    ///
    /// ```ignore
    /// // Select the second API flavor and the first snippet language.
    /// controller.set_example_selection(1, 0).await;
    /// ```
    pub async fn set_example_selection(&self, flavor: i32, snippet: i32) {
        {
            let mut state = self.state.lock().await;
            state.api_flavor = flavor;
            state.snippet = snippet;
        }
        self.with_ui(move |ui| {
            ui.api_flavor = flavor;
            ui.snippet = snippet;
        });
        self.refresh_example().await;
    }

    /// Switches the active UI language by picker index: updates the
    /// in-memory `Translations`, refreshes the UI translation table and tray labels,
    /// and — if the resolved language code actually differs from what's
    /// persisted — updates and (if writable) saves the config so the
    /// choice survives a restart. Also triggers an immediate log/status
    /// poll so any log lines rendered during this call reflect the new
    /// language's formatting where relevant.
    ///
    /// # Examples
    ///
    /// ```ignore
    /// // Switch to the language at index 1 of `crate::i18n::LANGUAGES`.
    /// controller.set_language(1).await;
    /// ```
    pub async fn set_language(self: &Arc<Self>, index: i32) {
        if let Ok(mut tr) = self.translations.lock() {
            tr.set_language_by_index(index.max(0) as usize);
        }
        let code = self
            .translations
            .lock()
            .map(|tr| tr.current().to_string())
            .unwrap_or_else(|_| "en".to_string());

        self.refresh_translations();
        self.push_tray_labels();

        let mut config = self.current_config().await;
        if config.language.as_deref() != Some(code.as_str()) {
            config.language = Some(code);
            self.state.lock().await.config = config.clone();
            if self.config_writable().await {
                if let Err(e) = config::save_config(&config).await {
                    tracing::warn!("failed to persist language: {e}");
                }
            } else {
                tracing::warn!("language not persisted: existing config could not be read");
            }
        }
        self.poll_logs_and_status().await;
    }

    /// Called once per second by the background poll task (and once
    /// on-demand from a few other call sites, e.g. after clearing logs or
    /// changing language): pulls the latest log lines and status from the
    /// `ServerManager`, and — only if the log content actually changed
    /// since the last poll (tracked via a cheap `(len, last_line)`
    /// signature rather than diffing full content) — reprocesses and
    /// republishes the log view. Also syncs the running-state UI flags
    /// from the server's real status, but only when no manual start/stop
    /// is currently [`Pending`], so this polling loop never fights with an
    /// in-flight manual operation over the UI's starting/stopping
    /// indicators.
    async fn poll_logs_and_status(&self) {
        let (lines, running) = {
            let server = self.server.lock().await;
            (server.get_logs(), server.get_status().status == "running")
        };

        let signature = (lines.len(), lines.last().cloned().unwrap_or_default());
        let changed = {
            let mut state = self.state.lock().await;
            let changed = state.last_log_signature.as_ref() != Some(&signature);
            if changed {
                state.last_log_signature = Some(signature);
            }
            changed
        };

        if changed {
            let processed = logs::process(&lines);
            let rows = ui_state::log_rows(&processed);
            let count_text = self.tf("eventsCaptured", &[("count", &lines.len().to_string())]);
            self.with_ui(move |ui| {
                ui.logs = rows;
                ui.logs_revision += 1;
                ui.logs_count_text = count_text;
            });
        }

        if self.state.lock().await.pending.is_none() {
            self.apply_running(running);
        }
        self.refresh_mcp().await;
    }

    /// Refreshes the usage/credit dashboard card from the gateway's
    /// `/usage` endpoint. No-ops immediately if there's no API key
    /// configured or the gateway isn't running (there's nothing to fetch).
    ///
    /// If usage has never been successfully loaded yet, shows the
    /// "loading" placeholder immediately; if a previous summary exists,
    /// keeps showing it but flags it as `loading` (so the UI can show a
    /// subtle in-place refresh indicator rather than blanking the card).
    /// When `initial` is `true` (the first refresh right after a
    /// successful start), retries up to 5 times with a 3-second delay
    /// between attempts, since the gateway may need a moment to fully
    /// warm up its upstream connection immediately after starting;
    /// otherwise (periodic/manual refreshes) it tries only once, on the
    /// assumption that a gateway that has been running for a while should
    /// already be responsive. On final failure, falls back to an error
    /// placeholder only if nothing had ever loaded before — an
    /// already-displayed summary is left showing rather than being
    /// replaced with an error, since stale-but-real numbers are more
    /// useful than an error message.
    ///
    /// # Examples
    ///
    /// ```ignore
    /// // Manual refresh: a single attempt, no startup retries.
    /// controller.refresh_usage(false).await;
    /// ```
    pub async fn refresh_usage(self: &Arc<Self>, initial: bool) {
        let config = self.current_config().await;
        if config.proxy_api_key.is_empty() || !self.is_running().await {
            return;
        }

        let existing_view = self
            .state
            .lock()
            .await
            .usage
            .as_ref()
            .map(ui_state::usage_view);
        let already_loaded = existing_view.is_some();
        match existing_view {
            None => self.with_ui(|ui| ui.usage = usage_placeholder(true, "")),
            Some(mut view) => {
                view.loading = true;
                self.with_ui(move |ui| ui.usage = view);
            }
        }

        let attempts = if initial { 5 } else { 1 };
        for attempt in 0..attempts {
            match api::fetch_usage(
                config.probe_host(),
                config.server_port,
                &config.proxy_api_key,
            )
            .await
            {
                Ok(summary) => {
                    if let Some(label) = summary.tray_label() {
                        self.queue_tray(|tray| tray.usage_text = Some(label));
                    }
                    let view = ui_state::usage_view(&summary);
                    self.state.lock().await.usage = Some(summary);
                    self.with_ui(move |ui| ui.usage = view);
                    return;
                }
                Err(e) => {
                    if attempt + 1 == attempts {
                        tracing::debug!("usage fetch failed: {e}");
                        if !already_loaded {
                            self.with_ui(move |ui| ui.usage = usage_placeholder(false, &e));
                        } else {
                            let view = self
                                .state
                                .lock()
                                .await
                                .usage
                                .as_ref()
                                .map(ui_state::usage_view);
                            if let Some(view) = view {
                                self.with_ui(move |ui| ui.usage = view);
                            }
                        }
                    } else {
                        tokio::time::sleep(Duration::from_secs(3)).await;
                    }
                }
            }
        }
    }

    /// Refreshes the model list from the gateway's `/v1/models` endpoint.
    /// No-ops if there's no API key configured or the gateway isn't
    /// running. Failures are logged at debug level and otherwise silent
    /// (leaving whatever model list is already shown, if any), since a
    /// model list is a secondary, non-critical piece of the dashboard.
    ///
    /// # Examples
    ///
    /// ```ignore
    /// controller.refresh_models().await;
    /// ```
    pub async fn refresh_models(&self) {
        let config = self.current_config().await;
        if config.proxy_api_key.is_empty() || !self.is_running().await {
            return;
        }

        self.with_ui(|ui| ui.models_loading = true);
        match api::fetch_models(
            config.probe_host(),
            config.server_port,
            &config.proxy_api_key,
        )
        .await
        {
            Ok(models) => {
                let rows = models.into_iter().map(|model| ModelRow {
                    id: model.id,
                    rate_text: model.rate_text,
                    description: model.description,
                    supports_thinking: model.supports_thinking,
                    excluded: model.excluded,
                });
                let (enabled, disabled) = ui_state::split_models(rows);
                self.with_ui(move |ui| {
                    ui.models = enabled;
                    ui.disabled_models = disabled;
                    ui.models_loading = false;
                });
            }
            Err(e) => {
                tracing::debug!("model list fetch failed: {e}");
                self.with_ui(|ui| ui.models_loading = false);
            }
        }
    }

    /// Applies `config` to the running gateway and MCP hub without a restart
    /// (see [`ServerManager::reload`]). While stopped only the hub's server
    /// list is refreshed, so the next start uses the saved settings anyway.
    async fn apply_to_running(&self, config: &AppConfig) -> Result<(), String> {
        let result = self.server.lock().await.reload(config).await;
        if let Err(e) = &result {
            tracing::warn!("could not apply settings to the running gateway: {e}");
        }
        result.map(|_| ())
    }

    /// Persists `config` (when the config file is writable) after an MCP
    /// change and applies it in place. Returns the user-facing error, if any.
    async fn commit_mcp(&self, config: AppConfig) -> Result<(), String> {
        let writable = {
            let mut state = self.state.lock().await;
            state.config = config.clone();
            state.last_mcp_signature = None;
            state.config_writable
        };
        let saved = if writable {
            config::save_config(&config).await
        } else {
            Err(self.t("saveFailed"))
        };
        let applied = self.apply_to_running(&config).await;
        self.refresh_mcp().await;
        saved?;
        applied.map_err(|e| format!("{}: {e}", self.t("applyFailed")))
    }

    fn set_mcp_error(&self, message: String) {
        self.with_ui(move |ui| ui.mcp_error = message);
    }

    /// Re-renders the MCP client connection snippet for the selected client.
    async fn refresh_mcp_snippet(&self) {
        let (endpoint, code, display) = {
            let state = self.state.lock().await;
            let c = &state.config;
            let client = mcp::Client::from_index(state.mcp_client);
            (
                mcp::endpoint(&c.server_host, c.server_port),
                mcp::client_snippet(client, &c.server_host, c.server_port, &c.proxy_api_key),
                mcp::client_snippet(
                    client,
                    &c.server_host,
                    c.server_port,
                    &examples::mask_key(&c.proxy_api_key),
                ),
            )
        };
        self.with_ui(move |ui| {
            ui.mcp_endpoint = endpoint;
            ui.mcp_client_code = code;
            ui.mcp_client_code_display = display;
        });
    }

    /// Records the selected client tab and re-renders its snippet.
    ///
    /// # Examples
    ///
    /// ```ignore
    /// controller.set_mcp_client(1).await;
    /// ```
    pub async fn set_mcp_client(&self, index: i32) {
        self.state.lock().await.mcp_client = index;
        self.with_ui(move |ui| ui.mcp_client = index);
        self.refresh_mcp_snippet().await;
    }

    /// Rebuilds the MCP page's server list from the saved config
    /// and the hub's runtime state. Called from the 1-second poll loop, so it
    /// skips the UI update when nothing changed.
    async fn refresh_mcp(&self) {
        let status = self.server.lock().await.mcp_status();
        let cfg = self.state.lock().await.config.mcp.clone();
        let running_label = |n: usize| self.tf("mcpRunning", &[("count", &n.to_string())]);
        let rows = mcp::server_rows(&cfg, &status, running_label);
        let sessions = self.tf("mcpSessions", &[("count", &status.sessions.to_string())]);
        let signature = format!("{rows:?}{sessions}");
        {
            let mut state = self.state.lock().await;
            if state.last_mcp_signature.as_deref() == Some(signature.as_str()) {
                return;
            }
            state.last_mcp_signature = Some(signature);
        }
        self.with_ui(move |ui| {
            ui.mcp_servers = rows;
            ui.mcp_sessions_text = sessions;
        });
    }

    /// Opens the editor on the saved server called `name`, or on a blank
    /// form when `name` is `None` or not a configured server.
    ///
    /// # Examples
    ///
    /// ```ignore
    /// controller.open_mcp_editor(None).await;
    /// ```
    pub async fn open_mcp_editor(&self, name: Option<String>) {
        let form = {
            let state = self.state.lock().await;
            match name
                .as_deref()
                .and_then(|n| state.config.mcp.servers.get(n).map(|s| (n, s)))
            {
                Some((n, server)) => mcp::to_form(n, server),
                None => mcp::blank_form(),
            }
        };
        self.with_ui(move |ui| {
            ui.mcp_form = form;
            ui.mcp_form_revision += 1;
            ui.mcp_form_error = String::new();
            ui.mcp_editing = true;
        });
    }

    fn form_error_text(&self, error: &mcp::FormError) -> String {
        self.tf(error.key, &[("detail", &error.detail)])
    }

    /// Validates the editor form, adds or updates the server, saves and
    /// applies it. The editor stays open with the error on failure.
    ///
    /// # Examples
    ///
    /// ```ignore
    /// controller.save_mcp_server(ui.snapshot().mcp_form).await;
    /// ```
    pub async fn save_mcp_server(&self, form: McpServerForm) {
        let mut config = self.current_config().await;
        if let Err(e) = mcp::upsert(&mut config.mcp.servers, &form) {
            let message = self.form_error_text(&e);
            self.with_ui(move |ui| ui.mcp_form_error = message);
            return;
        }
        self.with_ui(|ui| ui.mcp_saving = true);
        let result = self.commit_mcp(config).await;
        self.with_ui(move |ui| {
            ui.mcp_saving = false;
            match result {
                Ok(()) => {
                    ui.mcp_editing = false;
                    ui.mcp_error = String::new();
                }
                Err(e) => ui.mcp_form_error = e,
            }
        });
    }

    /// Deletes the server being edited, then saves and applies.
    ///
    /// # Examples
    ///
    /// ```ignore
    /// controller.delete_mcp_server("fetch".into()).await;
    /// ```
    pub async fn delete_mcp_server(&self, name: String) {
        let mut config = self.current_config().await;
        if config.mcp.servers.remove(&name).is_none() {
            self.with_ui(|ui| ui.mcp_editing = false);
            return;
        }
        let result = self.commit_mcp(config).await;
        self.with_ui(move |ui| match result {
            Ok(()) => {
                ui.mcp_editing = false;
                ui.mcp_error = String::new();
            }
            Err(e) => ui.mcp_form_error = e,
        });
    }

    /// Enables or disables a server from the list, saving and applying it.
    ///
    /// # Examples
    ///
    /// ```ignore
    /// controller.set_mcp_server_enabled("fetch".into(), false).await;
    /// ```
    pub async fn set_mcp_server_enabled(&self, name: String, enabled: bool) {
        let mut config = self.current_config().await;
        let Some(server) = config.mcp.servers.get_mut(&name) else {
            return;
        };
        server.enabled = enabled;
        match self.commit_mcp(config).await {
            Ok(()) => self.set_mcp_error(String::new()),
            Err(e) => self.set_mcp_error(e),
        }
    }

    /// Enables or disables a model from the models page: updates
    /// `excluded_models`, applies it to the running gateway immediately (no
    /// restart needed), persists the config and refreshes the model list.
    /// The change is kept in memory but not written to disk if the existing
    /// config file could not be read, matching
    /// [`set_language`](Self::set_language).
    ///
    /// # Examples
    ///
    /// ```ignore
    /// controller.set_model_enabled("glm-5".into(), false).await;
    /// ```
    pub async fn set_model_enabled(&self, model_id: String, enabled: bool) {
        let (config, writable) = {
            let mut state = self.state.lock().await;
            state.config.set_model_enabled(&model_id, enabled);
            (state.config.clone(), state.config_writable)
        };
        self.server
            .lock()
            .await
            .set_excluded_models(&config.excluded_models);
        if writable {
            if let Err(e) = config::save_config(&config).await {
                tracing::warn!("failed to persist excluded models: {e}");
            }
        } else {
            tracing::warn!("excluded models not persisted: existing config could not be read");
        }
        self.refresh_models().await;
    }

    /// Runs at application shutdown (after the GPUI event loop exits):
    /// stops the embedded gateway so it doesn't linger as an orphaned
    /// in-process task once the GUI process itself is about to exit.
    ///
    /// # Examples
    ///
    /// ```ignore
    /// // after the GPUI application has exited:
    /// runtime.block_on(controller.shutdown());
    /// ```
    pub async fn shutdown(self: &Arc<Self>) {
        let mut server = self.server.lock().await;
        let _ = server.stop().await;
    }

    /// Dispatches a [`TrayCommand`] (received from the tray menu, via
    /// `main.rs`'s `pump_tray` task) to the corresponding controller action.
    /// `ShowWindow`/`HideWindow` don't act directly — they stage a request
    /// via [`queue_tray`](Self::queue_tray) for `main.rs` to apply, since
    /// only the main/event-loop thread can touch the window's
    /// visibility, whereas `Quit` first runs a full [`shutdown`](Self::shutdown)
    /// before staging the quit request, so the gateway is stopped cleanly
    /// before the event loop actually exits.
    ///
    /// # Examples
    ///
    /// ```ignore
    /// use crate::tray::TrayCommand;
    /// controller.handle_tray_command(TrayCommand::RestartServer).await;
    /// ```
    pub async fn handle_tray_command(self: &Arc<Self>, command: TrayCommand) {
        match command {
            TrayCommand::StartServer => self.start_server().await,
            TrayCommand::StopServer => self.stop_server().await,
            TrayCommand::RestartServer => self.restart_server().await,
            TrayCommand::ShowWindow => self.queue_tray(|tray| tray.show_window = true),
            TrayCommand::HideWindow => self.queue_tray(|tray| tray.hide_window = true),
            TrayCommand::Quit => {
                self.shutdown().await;
                self.queue_tray(|tray| tray.quit = true);
            }
        }
    }

    /// Returns the full captured log buffer as ANSI-stripped plain text,
    /// for the "export logs" file-save action in `ui/app.rs`.
    ///
    /// # Examples
    ///
    /// ```ignore
    /// let text = controller.export_text().await;
    /// tokio::fs::write("lanius-logs.txt", text).await?;
    /// ```
    pub async fn export_text(&self) -> String {
        let server = self.server.lock().await;
        logs::export_text(&server.get_logs())
    }

    /// Clears the log buffer and the cached "last seen" log signature (so
    /// the next status poll doesn't think nothing changed just because the
    /// buffer is now empty), then immediately re-polls so the UI's log
    /// view reflects the clear right away rather than waiting for the next
    /// scheduled tick.
    ///
    /// # Examples
    ///
    /// ```ignore
    /// controller.clear_logs().await;
    /// ```
    pub async fn clear_logs(&self) {
        {
            let mut server = self.server.lock().await;
            server.clear_logs();
        }
        {
            let mut state = self.state.lock().await;
            state.last_log_signature = None;
        }
        self.poll_logs_and_status().await;
    }

    /// Pushes the current [`UpdateState`] into the UI's
    /// update-related fields (mirrored on both the sidebar's pill and
    /// the settings page's "Updates" card).
    fn publish_update_state(&self, state: &UpdateState) {
        let available = state.available.is_some();
        let latest_version = state
            .available
            .as_ref()
            .map(|u| u.version.to_string())
            .unwrap_or_default();
        let checking = state.checking;
        let installing = state.installing;
        let progress = state.progress;
        let error = state.error.clone().unwrap_or_default();
        self.with_ui(move |ui| {
            ui.update_available = available;
            ui.update_latest_version = latest_version;
            ui.update_checking = checking;
            ui.update_installing = installing;
            ui.update_progress = progress;
            ui.update_error = error;
        });
    }

    /// Checks GitHub for a newer release, called both by the periodic
    /// background task (see [`bootstrap`](Self::bootstrap)) and the
    /// "Check Now" button in Settings. Failures are logged and reflected in
    /// the UI's error text, but otherwise non-fatal — an update check is a
    /// convenience, never something that should block or crash the app.
    ///
    /// # Examples
    ///
    /// ```ignore
    /// let c = std::sync::Arc::clone(&controller);
    /// tokio::spawn(async move { c.check_for_updates().await });
    /// ```
    pub async fn check_for_updates(self: &Arc<Self>) {
        {
            let mut state = self.state.lock().await;
            state.update.checking = true;
            state.update.error = None;
            self.publish_update_state(&state.update);
        }

        let result = updater::check().await;

        let mut state = self.state.lock().await;
        state.update.checking = false;
        match result {
            Ok(available) => {
                state.update.available = available;
            }
            Err(e) => {
                tracing::warn!("update check failed: {e}");
                state.update.error = Some(e.to_string());
            }
        }
        self.publish_update_state(&state.update);
    }

    /// Downloads, verifies, and installs the update found by
    /// [`check_for_updates`](Self::check_for_updates), then relaunches into
    /// it. No-ops if no update is currently known to be available (the UI
    /// only shows the "Update & Restart" action once one is).
    ///
    /// On platforms/situations `updater::install` can't handle (see its
    /// docs — anything other than a normally-installed macOS app bundle),
    /// falls back to opening the release's GitHub page in a browser so the
    /// user can still update manually.
    ///
    /// # Examples
    ///
    /// ```ignore
    /// controller.check_for_updates().await;
    /// controller.install_update().await;
    /// ```
    pub async fn install_update(self: &Arc<Self>) {
        let Some(update) = self.state.lock().await.update.available.clone() else {
            return;
        };

        {
            let mut state = self.state.lock().await;
            state.update.installing = true;
            state.update.progress = 0.0;
            state.update.error = None;
            self.publish_update_state(&state.update);
        }

        let this = Arc::clone(self);
        let progress_update = move |downloaded: u64, total: u64| {
            if total > 0 {
                let fraction = downloaded as f32 / total as f32;
                let this = Arc::clone(&this);
                // `install` calls this synchronously from inside the async
                // download loop; queue the UI update rather than blocking
                // that loop on an `.await` for every chunk.
                tokio::spawn(async move {
                    let mut state = this.state.lock().await;
                    state.update.progress = fraction;
                    this.publish_update_state(&state.update);
                });
            }
        };

        match updater::install(&update, progress_update).await {
            Ok(installed_path) => {
                self.shutdown().await;
                if let Err(e) = updater::relaunch(&installed_path) {
                    tracing::error!("update installed but relaunch failed: {e}");
                    let mut state = self.state.lock().await;
                    state.update.installing = false;
                    state.update.error = Some(e.to_string());
                    self.publish_update_state(&state.update);
                    return;
                }
                self.queue_tray(|tray| tray.quit = true);
            }
            Err(updater::UpdaterError::UnsupportedPlatform) => {
                tracing::info!("in-app update unsupported here; opening the release page instead");
                updater::open_url(&update.release.html_url);
                let mut state = self.state.lock().await;
                state.update.installing = false;
                self.publish_update_state(&state.update);
            }
            Err(e) => {
                tracing::error!("update install failed: {e}");
                let mut state = self.state.lock().await;
                state.update.installing = false;
                state.update.error = Some(e.to_string());
                self.publish_update_state(&state.update);
            }
        }
    }

    /// Opens the GitHub release page in a browser for the currently known
    /// available update, if any — the fallback action when an in-app
    /// install can't proceed (unsupported platform, permission failure).
    ///
    /// # Examples
    ///
    /// ```ignore
    /// controller.open_release_page().await;
    /// ```
    pub async fn open_release_page(&self) {
        if let Some(update) = self.state.lock().await.update.available.as_ref() {
            updater::open_url(&update.release.html_url);
        }
    }
}

/// Writes `text` to the system clipboard, logging (rather than
/// propagating) any failure, since every call site here is a "copy"
/// button click where there is no meaningful recovery action beyond
/// letting the user know via logs if the platform clipboard is
/// unavailable.
///
/// # Examples
///
/// ```ignore
/// crate::controller::copy_to_clipboard("claude-sonnet-4-6");
/// ```
pub fn copy_to_clipboard(text: &str) {
    match arboard::Clipboard::new() {
        Ok(mut clipboard) => {
            if let Err(e) = clipboard.set_text(text.to_string()) {
                tracing::warn!("clipboard write failed: {e}");
            }
        }
        Err(e) => tracing::warn!("clipboard unavailable: {e}"),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn copy_to_clipboard_writes_the_text() {
        let Ok(mut clipboard) = arboard::Clipboard::new() else {
            eprintln!("no clipboard available, skipping");
            return;
        };
        let previous = clipboard.get_text().ok();

        super::copy_to_clipboard("claude-sonnet-4-6");
        assert_eq!(
            arboard::Clipboard::new()
                .and_then(|mut c| c.get_text())
                .ok()
                .as_deref(),
            Some("claude-sonnet-4-6")
        );

        if let Some(previous) = previous {
            let _ = clipboard.set_text(previous);
        }
    }
}
