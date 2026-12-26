//! Settings page: credentials, app behavior, the proxy API key, network
//! and updates. Edits are kept in the form until "Save" is pressed; the
//! language is applied immediately.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::group_box::{GroupBox, GroupBoxVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::radio::{Radio, RadioGroup};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::select::Select;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::tag::Tag;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, StyledExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::*;
use gpui_kit::{Context, IntoElement, Rems, SharedString, Window, div, rems};

use super::Lucide;
use super::app::{Copied, LaniusApp};
use super::widgets::{error_text, field, muted, setting_row};
use crate::types::ConfigForm;

/// Shared width of the selects and short inputs at the end of setting rows,
/// so their trailing and leading edges line up.
const FIELD_WIDTH: Rems = rems(7.);

const AUTH_METHODS: [(&str, &str, &str); 4] = [
    ("cli_db", "authCliDb", "tooltip_auth_cli_db"),
    ("creds_file", "authCredsFile", "tooltip_auth_creds_file"),
    (
        "refresh_token",
        "authRefreshToken",
        "tooltip_auth_refresh_token",
    ),
    ("api_key", "authApiKey", "tooltip_auth_api_key"),
];

/// Shown at the top right only when the last change needs attention:
/// it could not be saved, or the running gateway could not reload it.
pub fn header_actions(app: &LaniusApp, cx: &mut Context<LaniusApp>) -> impl IntoElement {
    let s = &app.state;
    h_flex()
        .gap_2()
        .when(!s.settings_error.is_empty(), |this| {
            this.child(Tag::danger().small().child(s.settings_error.clone()))
        })
        .when(s.show_restart_prompt, |this| {
            this.child(
                Button::new("restart-after-save")
                    .small()
                    .label(if s.is_restarting {
                        s.t("starting")
                    } else {
                        s.t("restartServer")
                    })
                    .loading(s.is_restarting)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.ui.update(|s| {
                            s.show_restart_prompt = false;
                            s.settings_error = String::new();
                        });
                        this.spawn(|c| async move { c.restart_server().await });
                        cx.notify();
                    })),
            )
        })
}

fn switch(
    id: &'static str,
    checked: bool,
    apply: fn(&mut ConfigForm, bool),
    cx: &mut Context<LaniusApp>,
) -> Switch {
    Switch::new(id)
        .checked(checked)
        .on_change(cx.listener(move |this, value: &bool, _, cx| {
            let value = *value;
            this.edit_form(|form| apply(form, value), cx);
        }))
}

pub fn render(app: &LaniusApp, _: &mut Window, cx: &mut Context<LaniusApp>) -> impl IntoElement {
    let content = v_flex()
        .gap_6()
        .pb_2()
        .pr_3()
        .child(credentials(app, cx))
        .child(behavior(app, cx))
        .child(api_key(app, cx))
        .child(network(app, cx))
        .child(updates(app, cx));

    div()
        .id("settings-scroll")
        .size_full()
        .child(content)
        .overflow_y_scrollbar()
}

fn credentials(app: &LaniusApp, cx: &mut Context<LaniusApp>) -> impl IntoElement {
    let s = &app.state;
    let method = s.form.auth_method.as_str();
    let selected = AUTH_METHODS.iter().position(|(m, ..)| *m == method);

    let methods = RadioGroup::horizontal("auth-method")
        .selected_index(selected)
        .on_change(cx.listener(|this, ix: &usize, _, cx| {
            if let Some((method, ..)) = AUTH_METHODS.get(*ix) {
                let method = method.to_string();
                this.edit_form(|form| form.auth_method = method, cx);
            }
        }))
        .children(
            AUTH_METHODS
                .iter()
                .map(|(m, label, hint)| Radio::new(*m).label(s.t(label)).tooltip(s.t(hint))),
        );

    let input = match method {
        "creds_file" => Some((
            s.t("credentialsFilePath"),
            Input::new(&app.settings.creds_file),
        )),
        "refresh_token" => Some((
            s.t("refreshToken"),
            Input::new(&app.settings.refresh_token).mask_toggle(),
        )),
        "api_key" => Some((
            s.t("kiroApiKey"),
            Input::new(&app.settings.kiro_api_key).mask_toggle(),
        )),
        "cli_db" => Some((
            s.t("sqliteDatabasePath"),
            Input::new(&app.settings.cli_db_file),
        )),
        _ => None,
    };

    GroupBox::new()
        .id("group-credentials")
        .fill()
        .child(methods)
        .when_some(input, |this, (label, input)| {
            this.child(field(label, input, cx))
        })
}

fn behavior(app: &LaniusApp, cx: &mut Context<LaniusApp>) -> impl IntoElement {
    let s = &app.state;
    let f = &s.form;
    let desc = |key: &str| Some(SharedString::from(s.t(key)));

    GroupBox::new()
        .id("group-behavior")
        .fill()
        .child(setting_row(
            Some(Icon::new(Lucide::Globe)),
            s.t("language"),
            None,
            Select::new(&app.settings.language).w(FIELD_WIDTH).small(),
            cx,
        ))
        .child(setting_row(
            Some(Icon::new(Lucide::Power)),
            s.t("autoLaunch"),
            desc("autoLaunchDesc"),
            switch("auto-launch", f.auto_launch, |f, v| f.auto_launch = v, cx),
            cx,
        ))
        .child(setting_row(
            Some(Icon::new(Lucide::Play)),
            s.t("autoStartServer"),
            desc("autoStartServerDesc"),
            switch(
                "auto-start-server",
                f.auto_start_server,
                |f, v| f.auto_start_server = v,
                cx,
            ),
            cx,
        ))
        .child(setting_row(
            Some(Icon::new(Lucide::RefreshCw)),
            s.t("autoCheckUpdates"),
            desc("autoCheckUpdatesDesc"),
            switch(
                "auto-check-updates",
                f.auto_check_updates,
                |f, v| f.auto_check_updates = v,
                cx,
            ),
            cx,
        ))
        .child(setting_row(
            Some(Icon::new(Lucide::Plug)),
            s.t("mcpEnable"),
            desc("mcpEnableDesc"),
            switch("mcp-enabled", f.mcp_enabled, |f, v| f.mcp_enabled = v, cx),
            cx,
        ))
        .child(setting_row(
            Some(Icon::new(Lucide::Terminal)),
            s.t("logLevel"),
            desc("logLevelDesc"),
            Select::new(&app.settings.log_level).w(FIELD_WIDTH).small(),
            cx,
        ))
}

fn api_key(app: &LaniusApp, cx: &mut Context<LaniusApp>) -> impl IntoElement {
    let s = &app.state;
    let copied = app.copied == Some(Copied::Key);
    let show = app.show_key;

    GroupBox::new()
        .id("group-api-key")
        .fill()
        .title(
            h_flex()
                .gap_1p5()
                .child(s.t("proxyApiKey"))
                .child(super::widgets::hint(
                    "proxy-api-key",
                    s.t("clientsIncludeKey"),
                    cx,
                )),
        )
        .child(
            h_flex()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .child(Input::new(&app.settings.proxy_api_key)),
                )
                .child(
                    Button::new("toggle-key")
                        .ghost()
                        .icon(if show { Lucide::EyeOff } else { Lucide::Eye })
                        .accessibility_label(if show {
                            s.t("tooltip_hide_key")
                        } else {
                            s.t("tooltip_show_key")
                        })
                        .on_click(
                            cx.listener(|this, _, window, cx| this.toggle_show_key(window, cx)),
                        ),
                )
                .child(
                    Button::new("copy-key")
                        .ghost()
                        .icon(if copied { Lucide::Check } else { Lucide::Copy })
                        .accessibility_label(s.t("tooltip_copy_key"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            let key = this.state.form.proxy_api_key.clone();
                            this.copy(Copied::Key, key, cx);
                        })),
                )
                .child(
                    Button::new("generate-key")
                        .ghost()
                        .icon(Lucide::Shuffle)
                        .accessibility_label(s.t("tooltip_generate"))
                        .tooltip(s.t("tooltip_generate"))
                        .on_click(cx.listener(|this, _, window, cx| this.generate_key(window, cx))),
                ),
        )
}

fn network(app: &LaniusApp, cx: &mut Context<LaniusApp>) -> impl IntoElement {
    let s = &app.state;
    GroupBox::new()
        .id("group-network")
        .fill()
        .child(setting_row(
            Some(Icon::new(Lucide::Wifi)),
            s.t("enableLanAccess"),
            Some(s.t("lanAccessDesc").into()),
            switch("lan-access", s.form.lan_access, |f, v| f.lan_access = v, cx),
            cx,
        ))
        .child(setting_row(
            Some(Icon::new(Lucide::EthernetPort)),
            s.t("serverPort"),
            Some(s.t("serverPortDesc").into()),
            Input::new(&app.settings.server_port).w(FIELD_WIDTH).small(),
            cx,
        ))
}

fn updates(app: &LaniusApp, cx: &mut Context<LaniusApp>) -> impl IntoElement {
    let s = &app.state;
    let status = if !s.update_error.is_empty() {
        error_text(format!("{}: {}", s.t("updateFailed"), s.update_error), cx).into_any_element()
    } else if s.update_installing {
        muted(
            format!(
                "{} {}%",
                s.t("updateInstalling"),
                (s.update_progress * 100.0).round() as i32
            ),
            cx,
        )
        .into_any_element()
    } else if s.update_available {
        div()
            .text_sm()
            .font_medium()
            .text_color(cx.theme().warning)
            .child(format!(
                "{}: v{}",
                s.t("updateAvailable"),
                s.update_latest_version
            ))
            .into_any_element()
    } else if !s.update_checking {
        div()
            .text_sm()
            .text_color(cx.theme().success)
            .child(s.t("updateUpToDate"))
            .into_any_element()
    } else {
        div().into_any_element()
    };

    let action =
        if s.update_available && !s.update_installing {
            Button::new("update-now")
                .primary()
                .small()
                .icon(Lucide::Download)
                .label(s.t("updateNow"))
                .on_click(cx.listener(|this, _, _, _| {
                    this.spawn(|c| async move { c.install_update().await })
                }))
                .into_any_element()
        } else if !s.update_available {
            Button::new("check-updates")
                .outline()
                .small()
                .icon(Lucide::RefreshCw)
                .label(if s.update_checking {
                    s.t("updateChecking")
                } else {
                    s.t("updateCheckNow")
                })
                .loading(s.update_checking)
                .disabled(s.update_checking)
                .on_click(cx.listener(|this, _, _, _| {
                    this.spawn(|c| async move { c.check_for_updates().await })
                }))
                .into_any_element()
        } else {
            div().into_any_element()
        };

    GroupBox::new()
        .id("group-updates")
        .fill()
        .title(s.t("updatesSection"))
        .child(
            h_flex()
                .justify_between()
                .gap_4()
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_1()
                        .child(
                            h_flex()
                                .flex_wrap()
                                .gap_x_3()
                                .child(muted(
                                    format!(
                                        "{} v{}",
                                        s.t("updateCurrentVersion"),
                                        crate::api::app_version()
                                    ),
                                    cx,
                                ))
                                .child(status),
                        )
                        .when(!s.update_error.is_empty() && s.update_available, |this| {
                            this.child(
                                Button::new("view-release")
                                    .link()
                                    .small()
                                    .label(s.t("updateViewRelease"))
                                    .on_click(cx.listener(|this, _, _, _| {
                                        this.spawn(|c| async move { c.open_release_page().await })
                                    })),
                            )
                        }),
                )
                .child(action),
        )
}
