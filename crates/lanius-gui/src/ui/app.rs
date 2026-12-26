//! The root view: owns per-window UI state and routes user actions to the
//! [`Controller`].
//!
//! Durable state lives in the shared [`UiState`] (see `app_state.rs`); this
//! view keeps a snapshot of it for rendering plus the entities that GPUI Kit
//! controls need (text inputs, selects, the log list). When the controller
//! publishes a new form (`form_revision` / `mcp_form_revision`), the view
//! refills the matching inputs; user edits flow back the other way through
//! input subscriptions.

use std::sync::Arc;
use std::time::Duration;

use gpui_kit::component::button::ButtonVariant;
use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::component::select::{SelectEvent, SelectState};
use gpui_kit::component::{
    ActiveTheme as _, IndexPath, Sizable as _, StyledExt as _, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::*;
use gpui_kit::{
    App, Context, Entity, FollowMode, IntoElement, ListAlignment, ListState, Render, Subscription,
    Task, Window, div, px,
};

use crate::app_state::{Page, UiHandle, UiState};
use crate::config;
use crate::controller::{Controller, copy_to_clipboard};
use crate::types::{ConfigForm, McpServerForm};

/// Log levels offered in Settings, in severity order.
pub const LOG_LEVELS: [&str; 5] = ["ERROR", "WARN", "INFO", "DEBUG", "TRACE"];

/// Writes one text input's value into its form field.
type SetField<F> = fn(&mut F, String);

/// Which "copied" confirmation is currently shown. Each resets after 2 s.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Copied {
    Key,
    Example,
    McpEndpoint,
    McpClient,
}

/// Text inputs backing the settings form.
pub struct SettingsInputs {
    pub cli_db_file: Entity<InputState>,
    pub creds_file: Entity<InputState>,
    pub refresh_token: Entity<InputState>,
    pub kiro_api_key: Entity<InputState>,
    pub proxy_api_key: Entity<InputState>,
    pub server_port: Entity<InputState>,
    pub language: Entity<SelectState<Vec<String>>>,
    pub log_level: Entity<SelectState<Vec<&'static str>>>,
}

/// Text inputs backing the MCP server editor.
pub struct McpInputs {
    pub name: Entity<InputState>,
    pub command: Entity<InputState>,
    pub url: Entity<InputState>,
    pub cwd: Entity<InputState>,
    pub idle_timeout: Entity<InputState>,
    pub args: Entity<TextareaState>,
    pub env: Entity<TextareaState>,
    pub headers: Entity<TextareaState>,
}

pub struct LaniusApp {
    pub(super) ui: UiHandle,
    pub(super) controller: Arc<Controller>,
    pub(super) handle: tokio::runtime::Handle,
    pub(super) state: UiState,

    pub(super) settings: SettingsInputs,
    pub(super) mcp: McpInputs,
    pub(super) logs: ListState,
    pub(super) log_follow: bool,
    pub(super) show_key: bool,
    pub(super) show_disabled_models: bool,
    pub(super) copied: Option<Copied>,

    form_revision: u64,
    mcp_form_revision: u64,
    language_count: usize,
    /// Set while the view itself writes into inputs, so their change events
    /// are not reported back as user edits.
    syncing: bool,
    copied_reset: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl LaniusApp {
    pub fn new(
        ui: UiHandle,
        controller: Arc<Controller>,
        handle: tokio::runtime::Handle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let state = ui.snapshot();
        let input = |placeholder: &str, window: &mut Window, cx: &mut Context<Self>| {
            let placeholder = placeholder.to_string();
            cx.new(|cx| InputState::new(window, cx).placeholder(placeholder))
        };
        let secret = |placeholder: &str, window: &mut Window, cx: &mut Context<Self>| {
            let placeholder = placeholder.to_string();
            cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(placeholder)
                    .masked(true)
            })
        };
        let textarea = |placeholder: &str, window: &mut Window, cx: &mut Context<Self>| {
            let placeholder = placeholder.to_string();
            cx.new(|cx| {
                TextareaState::new(window, cx)
                    .placeholder(placeholder)
                    .auto_grow(3, 6)
            })
        };

        let settings = SettingsInputs {
            cli_db_file: input("~/.local/share/kiro-cli/data.sqlite3", window, cx),
            creds_file: input("~/.aws/sso/cache/kiro-auth-token.json", window, cx),
            refresh_token: secret("ey…", window, cx),
            kiro_api_key: secret("ksk_…", window, cx),
            proxy_api_key: secret("sk-…", window, cx),
            server_port: input("18000", window, cx),
            language: cx.new(|cx| SelectState::new(state.languages.clone(), None, window, cx)),
            log_level: cx.new(|cx| SelectState::new(LOG_LEVELS.to_vec(), None, window, cx)),
        };
        let mcp = McpInputs {
            name: input("fetch", window, cx),
            command: input("uvx", window, cx),
            url: input("https://example.com/mcp", window, cx),
            cwd: input("~/work/project", window, cx),
            idle_timeout: input("600", window, cx),
            args: textarea("mcp-server-fetch", window, cx),
            env: textarea("KEY=value", window, cx),
            headers: textarea("Authorization: Bearer …", window, cx),
        };

        let logs = ListState::new(state.logs.len(), ListAlignment::Top, px(400.));
        logs.set_follow_mode(FollowMode::Tail);

        let mut subscriptions = Vec::new();
        Self::subscribe_settings(&settings, window, cx, &mut subscriptions);
        Self::subscribe_mcp(&mcp, window, cx, &mut subscriptions);

        let mut this = Self {
            ui,
            controller,
            handle,
            state,
            settings,
            mcp,
            logs,
            log_follow: true,
            show_key: false,
            show_disabled_models: false,
            copied: None,
            form_revision: 0,
            mcp_form_revision: 0,
            language_count: 0,
            syncing: false,
            copied_reset: None,
            _subscriptions: subscriptions,
        };
        this.sync_inputs(window, cx);
        this
    }

    fn subscribe_settings(
        inputs: &SettingsInputs,
        window: &mut Window,
        cx: &mut Context<Self>,
        subscriptions: &mut Vec<Subscription>,
    ) {
        let text_fields: [(&Entity<InputState>, SetField<ConfigForm>); 6] = [
            (&inputs.cli_db_file, |f, v| f.cli_db_file = v),
            (&inputs.creds_file, |f, v| f.creds_file = v),
            (&inputs.refresh_token, |f, v| f.refresh_token = v),
            (&inputs.kiro_api_key, |f, v| f.kiro_api_key = v),
            (&inputs.proxy_api_key, |f, v| f.proxy_api_key = v),
            (&inputs.server_port, |f, v| f.server_port = v),
        ];
        for (entity, apply) in text_fields {
            subscriptions.push(cx.subscribe_in(
                entity,
                window,
                move |this, state, event: &InputEvent, _, cx| {
                    if this.syncing {
                        return;
                    }
                    match event {
                        // Text is saved when editing ends, not per keystroke:
                        // a port change rebinds the listener.
                        InputEvent::Change => {
                            let value = state.read(cx).value().to_string();
                            this.stage_form(|form| apply(form, value));
                        }
                        InputEvent::Blur | InputEvent::PressEnter { .. } => this.save_form(),
                        InputEvent::Focus => {}
                    }
                },
            ));
        }

        subscriptions.push(cx.subscribe_in(
            &inputs.language,
            window,
            |this, state, event: &SelectEvent<Vec<String>>, _, cx| {
                if !matches!(event, SelectEvent::Confirm(Some(_))) || this.syncing {
                    return;
                }
                if let Some(ix) = state.read(cx).selected_index(cx) {
                    let row = ix.row;
                    this.spawn(move |c| async move { c.set_language(row as i32).await });
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &inputs.log_level,
            window,
            |this, _, event: &SelectEvent<Vec<&'static str>>, _, cx| {
                if this.syncing {
                    return;
                }
                if let SelectEvent::Confirm(Some(level)) = event {
                    let level = level.to_string();
                    this.edit_form(|form| form.log_level = level, cx);
                }
            },
        ));
    }

    fn subscribe_mcp(
        inputs: &McpInputs,
        window: &mut Window,
        cx: &mut Context<Self>,
        subscriptions: &mut Vec<Subscription>,
    ) {
        let lines: [(&Entity<InputState>, SetField<McpServerForm>); 5] = [
            (&inputs.name, |f, v| f.name = v),
            (&inputs.command, |f, v| f.command = v),
            (&inputs.url, |f, v| f.url = v),
            (&inputs.cwd, |f, v| f.cwd = v),
            (&inputs.idle_timeout, |f, v| f.idle_timeout = v),
        ];
        for (entity, apply) in lines {
            subscriptions.push(cx.subscribe_in(
                entity,
                window,
                move |this, state, event: &InputEvent, _, cx| {
                    if matches!(event, InputEvent::Change) && !this.syncing {
                        let value = state.read(cx).value().to_string();
                        this.edit_mcp_form(|form| apply(form, value));
                    }
                },
            ));
        }
        let areas: [(&Entity<TextareaState>, SetField<McpServerForm>); 3] = [
            (&inputs.args, |f, v| f.args = v),
            (&inputs.env, |f, v| f.env = v),
            (&inputs.headers, |f, v| f.headers = v),
        ];
        for (entity, apply) in areas {
            subscriptions.push(cx.subscribe_in(
                entity,
                window,
                move |this, state, event: &InputEvent, _, cx| {
                    if matches!(event, InputEvent::Change) && !this.syncing {
                        let value = state.read(cx).value().to_string();
                        this.edit_mcp_form(|form| apply(form, value));
                    }
                },
            ));
        }
    }

    /// Takes a fresh snapshot of the shared state and re-renders. Called by
    /// the shell whenever the controller publishes a change.
    pub fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let previous_logs = self.state.logs_revision;
        self.state = self.ui.snapshot();
        if self.state.logs_revision != previous_logs {
            self.logs.reset(self.state.logs.len());
            if self.log_follow {
                self.logs.scroll_to_end();
            }
        }
        if !self.state.mcp_enabled && self.state.page == Page::Mcp {
            self.ui.update(|s| s.page = Page::Settings);
            self.state.page = Page::Settings;
        }
        self.sync_inputs(window, cx);
        cx.notify();
    }

    #[cfg(test)]
    pub fn log_rows_shown(&self) -> usize {
        self.logs.item_count()
    }

    #[cfg(test)]
    pub fn log_revision_shown(&self) -> u64 {
        self.state.logs_revision
    }

    /// Refills inputs whose source data the controller replaced.
    fn sync_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.syncing = true;
        if self.form_revision != self.state.form_revision {
            self.form_revision = self.state.form_revision;
            let form = self.state.form.clone();
            let s = &self.settings;
            for (entity, value) in [
                (&s.cli_db_file, &form.cli_db_file),
                (&s.creds_file, &form.creds_file),
                (&s.refresh_token, &form.refresh_token),
                (&s.kiro_api_key, &form.kiro_api_key),
                (&s.proxy_api_key, &form.proxy_api_key),
                (&s.server_port, &form.server_port),
            ] {
                let value = value.clone();
                entity.update(cx, |state, cx| state.set_value(value, window, cx));
            }
            let level = log_level_index(&form.log_level);
            s.log_level.update(cx, |state, cx| {
                state.set_selected_index(Some(IndexPath::default().row(level)), window, cx)
            });
        }

        let placeholder_cli = self.state.detected_cli_dbs.first().cloned();
        let placeholder_creds = self.state.detected_creds_files.first().cloned();
        if let Some(path) = placeholder_cli {
            self.settings
                .cli_db_file
                .update(cx, |state, cx| state.set_placeholder(path, window, cx));
        }
        if let Some(path) = placeholder_creds {
            self.settings
                .creds_file
                .update(cx, |state, cx| state.set_placeholder(path, window, cx));
        }

        if self.language_count != self.state.languages.len()
            || self
                .settings
                .language
                .read(cx)
                .selected_index(cx)
                .map(|i| i.row)
                != Some(self.state.language_index)
        {
            self.language_count = self.state.languages.len();
            let languages = self.state.languages.clone();
            let index = self.state.language_index;
            self.settings.language.update(cx, |state, cx| {
                state.set_items(languages, window, cx);
                state.set_selected_index(Some(IndexPath::default().row(index)), window, cx);
            });
        }

        if self.mcp_form_revision != self.state.mcp_form_revision {
            self.mcp_form_revision = self.state.mcp_form_revision;
            let form = self.state.mcp_form.clone();
            let m = &self.mcp;
            for (entity, value) in [
                (&m.name, &form.name),
                (&m.command, &form.command),
                (&m.url, &form.url),
                (&m.cwd, &form.cwd),
                (&m.idle_timeout, &form.idle_timeout),
            ] {
                let value = value.clone();
                entity.update(cx, |state, cx| state.set_value(value, window, cx));
            }
            for (entity, value) in [
                (&m.args, &form.args),
                (&m.env, &form.env),
                (&m.headers, &form.headers),
            ] {
                let value = value.clone();
                entity.update(cx, |state, cx| state.set_value(value, window, cx));
            }
        }
        self.syncing = false;
    }

    /// Runs `f` on a clone of the controller on the Tokio runtime.
    pub(super) fn spawn<F, Fut>(&self, f: F)
    where
        F: FnOnce(Arc<Controller>) -> Fut,
        Fut: std::future::Future<Output = ()> + Send + 'static,
    {
        self.handle.spawn(f(Arc::clone(&self.controller)));
    }

    /// Records a settings edit without saving it yet (text being typed).
    fn stage_form(&mut self, f: impl FnOnce(&mut ConfigForm)) {
        f(&mut self.state.form);
        let form = self.state.form.clone();
        self.ui.update(|s| s.form = form);
    }

    /// Saves and applies the settings form as it is now.
    fn save_form(&self) {
        let form = self.state.form.clone();
        self.spawn(move |c| async move { c.apply_settings(form).await });
    }

    /// Applies a settings edit and saves it immediately.
    pub(super) fn edit_form(&mut self, f: impl FnOnce(&mut ConfigForm), cx: &mut Context<Self>) {
        self.stage_form(f);
        self.save_form();
        cx.notify();
    }

    /// Applies a user edit to the MCP editor form.
    pub(super) fn edit_mcp_form(&mut self, f: impl FnOnce(&mut McpServerForm)) {
        f(&mut self.state.mcp_form);
        let form = self.state.mcp_form.clone();
        self.ui.update(|s| s.mcp_form = form);
    }

    pub(super) fn set_page(&mut self, page: Page, cx: &mut Context<Self>) {
        self.state.page = page;
        self.ui.update(|s| s.page = page);
        cx.notify();
    }

    pub(super) fn set_mcp_tab(&mut self, tab: usize, cx: &mut Context<Self>) {
        self.state.mcp_tab = tab;
        self.ui.update(|s| s.mcp_tab = tab);
        cx.notify();
    }

    /// Asks before deleting the MCP server open in the editor; deletion
    /// cannot be undone.
    pub(super) fn confirm_delete_server(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.state.mcp_form.original_name.clone();
        let title = self.state.t("mcpDeleteTitle").replace("{name}", &name);
        let description = self.state.t("mcpDeleteDesc");
        let ok = self.state.t("mcpDelete");
        let cancel = self.state.t("mcpCancel");
        let view = cx.entity().downgrade();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let view = view.clone();
            let name = name.clone();
            alert
                .title(title.clone())
                .description(description.clone())
                .confirm()
                .ok_text(ok.clone())
                .ok_variant(ButtonVariant::Danger)
                .cancel_text(cancel.clone())
                .on_ok(move |_, _, cx| {
                    let name = name.clone();
                    let _ = view.update(cx, |this, _| {
                        this.spawn(move |c| async move { c.delete_mcp_server(name).await })
                    });
                    true
                })
        });
    }

    pub(super) fn close_mcp_editor(&mut self, cx: &mut Context<Self>) {
        self.state.mcp_editing = false;
        self.ui.update(|s| s.mcp_editing = false);
        cx.notify();
    }

    /// Copies `text` and shows the matching "copied" confirmation for 2 s.
    pub(super) fn copy(&mut self, which: Copied, text: String, cx: &mut Context<Self>) {
        copy_to_clipboard(&text);
        self.copied = Some(which);
        self.copied_reset = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(2)).await;
            let _ = this.update(cx, |this, cx| {
                this.copied = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(super) fn generate_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let key = config::generate_api_key();
        self.syncing = true;
        self.settings
            .proxy_api_key
            .update(cx, |state, cx| state.set_value(key.clone(), window, cx));
        self.syncing = false;
        self.edit_form(|form| form.proxy_api_key = key, cx);
    }

    pub(super) fn toggle_show_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_key = !self.show_key;
        let masked = !self.show_key;
        self.settings
            .proxy_api_key
            .update(cx, |state, cx| state.set_masked(masked, window, cx));
        cx.notify();
    }

    pub(super) fn export_logs(&mut self, cx: &mut Context<Self>) {
        let Some(path) = rfd::FileDialog::new()
            .set_file_name(format!("lanius-logs-{}.txt", unix_seconds()))
            .add_filter("Text Files", &["txt"])
            .save_file()
        else {
            return;
        };
        self.spawn(move |c| async move {
            let text = c.export_text().await;
            if let Err(e) = tokio::fs::write(&path, text).await {
                tracing::warn!("failed to export logs to {}: {e}", path.display());
            }
        });
        cx.notify();
    }

    pub(super) fn set_log_follow(&mut self, follow: bool, cx: &mut Context<Self>) {
        self.log_follow = follow;
        if follow {
            self.logs.set_follow_mode(FollowMode::Tail);
            self.logs.scroll_to_end();
        } else {
            self.logs.set_follow_mode(FollowMode::Normal);
        }
        cx.notify();
    }

    fn render_loading(&self, cx: &App) -> impl IntoElement {
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap_4()
            .bg(cx.theme().background)
            .child(gpui_kit::component::spinner::Spinner::new().large())
            .child(super::widgets::muted(self.state.t("loadingConfig"), cx))
    }

    fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let state = &self.state;
        let (title, description) = match state.page {
            Page::Dashboard => (state.t("dashboard"), None),
            Page::Models => (state.t("supportedModels"), Some(state.t("modelsDesc"))),
            Page::Mcp => (state.t("tabMcp"), Some(state.t("mcpDesc"))),
            Page::Logs => (state.t("tabLogs"), None),
            Page::Settings => (state.t("tabSettings"), None),
        };
        let trailing = match state.page {
            Page::Settings => super::settings::header_actions(self, cx).into_any_element(),
            Page::Mcp if !state.mcp_editing => {
                super::mcp::header_actions(self, cx).into_any_element()
            }
            _ => div().into_any_element(),
        };

        h_flex()
            .w_full()
            .gap_4()
            .px_8()
            .pt_6()
            .pb_4()
            .justify_between()
            .items_start()
            .child(
                v_flex().flex_1().min_w_0().gap_1().child(
                    h_flex()
                        .gap_3()
                        .child(
                            div()
                                .text_2xl()
                                .font_bold()
                                .text_color(cx.theme().foreground)
                                .child(title),
                        )
                        .when_some(description, |this, d| {
                            this.child(super::widgets::hint("page", d, cx))
                        })
                        .when(!state.config_error.is_empty(), |this| {
                            this.child(
                                gpui_kit::component::tag::Tag::danger()
                                    .small()
                                    .child(state.t("configurationError")),
                            )
                        }),
                ),
            )
            .child(trailing)
    }
}

impl Render for LaniusApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.state.config_loading {
            return self.render_loading(cx).into_any_element();
        }

        let content = match self.state.page {
            Page::Dashboard => super::dashboard::render(self, window, cx).into_any_element(),
            Page::Models => super::models::render(self, window, cx).into_any_element(),
            Page::Mcp => super::mcp::render(self, window, cx).into_any_element(),
            Page::Logs => super::logs::render(self, window, cx).into_any_element(),
            Page::Settings => super::settings::render(self, window, cx).into_any_element(),
        };

        h_flex()
            .size_full()
            .items_stretch()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(super::sidebar::render(self, window, cx))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .pt(super::TITLE_BAR_INSET)
                    .child(self.render_header(cx))
                    .child(div().flex_1().min_h_0().px_8().pb_6().child(content)),
            )
            .into_any_element()
    }
}

pub fn log_level_index(level: &str) -> usize {
    match level {
        "ERROR" => 0,
        "WARN" | "WARNING" => 1,
        "DEBUG" => 3,
        "TRACE" => 4,
        _ => 2,
    }
}

/// Current Unix time in whole seconds, used for the default export filename.
fn unix_seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_level_maps_to_select_rows() {
        assert_eq!(LOG_LEVELS[log_level_index("ERROR")], "ERROR");
        assert_eq!(LOG_LEVELS[log_level_index("WARNING")], "WARN");
        assert_eq!(LOG_LEVELS[log_level_index("DEBUG")], "DEBUG");
        assert_eq!(LOG_LEVELS[log_level_index("TRACE")], "TRACE");
        assert_eq!(LOG_LEVELS[log_level_index("")], "INFO");
    }
}
