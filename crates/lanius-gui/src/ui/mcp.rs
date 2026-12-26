//! MCP page: shared MCP servers, client connection snippets, and the
//! add/edit server editor.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, Textarea};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::tag::Tag;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, StyledExt as _, h_flex,
    separator::Separator, v_flex,
};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, IntoElement, SharedString, Window, div};

use super::Lucide;
use super::app::{Copied, LaniusApp};
use super::widgets::{code_block, empty_state, error_text, field, field_with_hint, muted, panel};

const CLIENTS: [&str; 4] = ["OpenCode", "Claude Code", "Codex", "URL"];

/// Page tabs, shown in the header while the editor is closed.
pub fn header_actions(app: &LaniusApp, cx: &mut Context<LaniusApp>) -> impl IntoElement {
    let s = &app.state;
    let tabs = TabBar::new("mcp-tabs")
        .segmented()
        .small()
        .selected_index(s.mcp_tab)
        .on_click(cx.listener(|this, ix: &usize, _, cx| this.set_mcp_tab(*ix, cx)))
        .child(Tab::new().label(s.t("mcpServers")))
        .child(Tab::new().label(s.t("mcpConnect")));
    h_flex().gap_2().child(tabs)
}

pub fn render(
    app: &LaniusApp,
    window: &mut Window,
    cx: &mut Context<LaniusApp>,
) -> impl IntoElement {
    if app.state.mcp_editing {
        return editor(app, window, cx).into_any_element();
    }
    let error = app.state.mcp_error.clone();
    let body = match app.state.mcp_tab {
        1 => connect(app, cx).into_any_element(),
        _ => servers(app, cx).into_any_element(),
    };
    v_flex()
        .size_full()
        .gap_3()
        .when(!error.is_empty(), |this| {
            this.child(gpui_kit::component::alert::Alert::error("mcp-error", error))
        })
        .child(div().flex_1().min_h_0().child(body))
        .into_any_element()
}

fn servers(app: &LaniusApp, cx: &mut Context<LaniusApp>) -> impl IntoElement {
    let s = &app.state;
    let endpoint_copied = app.copied == Some(Copied::McpEndpoint);

    let toolbar = h_flex()
        .gap_3()
        .child(
            h_flex()
                .gap_1()
                .pl_3()
                .pr_1()
                .py_1()
                .rounded(cx.theme().radius)
                .bg(cx.theme().muted)
                .child(
                    div()
                        .font_family(cx.theme().mono_font_family.clone())
                        .text_sm()
                        .child(s.mcp_endpoint.clone()),
                )
                .child(
                    Button::new("copy-endpoint")
                        .ghost()
                        .xsmall()
                        .icon(if endpoint_copied {
                            Lucide::Check
                        } else {
                            Lucide::Copy
                        })
                        .accessibility_label(s.t("copy"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            let endpoint = this.state.mcp_endpoint.clone();
                            this.copy(Copied::McpEndpoint, endpoint, cx);
                        })),
                ),
        )
        .map(|this| {
            if s.is_running {
                this.child(muted(s.mcp_sessions_text.clone(), cx))
            } else {
                this.child(
                    div()
                        .id("mcp-gateway-off")
                        .child(Tag::warning().small().child(s.t("mcpGatewayOff")))
                        .tooltip({
                            let text = s.t("mcpGatewayStopped");
                            move |window, cx| {
                                gpui_kit::component::tooltip::Tooltip::new(text.clone())
                                    .build(window, cx)
                            }
                        }),
                )
            }
        })
        .child(div().flex_1())
        .child(
            Button::new("mcp-add")
                .small()
                .icon(Lucide::Plus)
                .label(format!("{}…", s.t("mcpAddServer")))
                .on_click(cx.listener(|this, _, _, _| {
                    this.spawn(|c| async move { c.open_mcp_editor(None).await })
                })),
        );

    let list: AnyElement = if s.mcp_servers.is_empty() {
        empty_state(Icon::new(Lucide::Plug), s.t("mcpNoServers"), cx).into_any_element()
    } else {
        let mut rows = v_flex().gap_1().pr_3();
        for server in &s.mcp_servers {
            let dot = if server.running {
                cx.theme().success
            } else if server.enabled {
                cx.theme().muted_foreground
            } else {
                cx.theme().border
            };
            let scope = match server.scope.as_str() {
                "project" => format!(" · {}", s.t("mcpScopeProject")),
                "session" => format!(" · {}", s.t("mcpScopeSession")),
                _ => String::new(),
            };
            let name = server.name.clone();
            let toggle_name = server.name.clone();
            // The row body is a ghost Button that opens the editor; the
            // enable switch sits beside it, not inside it.
            let open_editor =
                Button::new(SharedString::from(format!("mcp-server-{}", server.name)))
                    .ghost()
                    .flex_1()
                    .min_w_0()
                    .h_auto()
                    .px_3()
                    .py_2()
                    .justify_start()
                    .accessibility_label(format!("{} {}", s.t("mcpEditServer"), server.name))
                    .on_click(cx.listener(move |this, _, _, _| {
                        let name = name.clone();
                        this.spawn(move |c| async move { c.open_mcp_editor(Some(name)).await })
                    }))
                    .child(
                        h_flex()
                            .w_full()
                            .gap_3()
                            .child(div().size_2().flex_shrink_0().rounded_full().bg(dot))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .items_start()
                                    .gap_0p5()
                                    .when(!server.enabled, |this| this.opacity(0.5))
                                    .child(
                                        h_flex()
                                            .gap_2()
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .font_semibold()
                                                    .child(server.name.clone()),
                                            )
                                            .child(muted(
                                                format!("{}{scope}", server.transport),
                                                cx,
                                            )),
                                    )
                                    .child(
                                        div()
                                            .font_family(cx.theme().mono_font_family.clone())
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .truncate()
                                            .child(server.target.clone()),
                                    ),
                            )
                            .when(!server.runtime.is_empty(), |this| {
                                this.child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().success)
                                        .child(server.runtime.clone()),
                                )
                            }),
                    );
            rows = rows.child(
                h_flex().gap_2().pr_3().child(open_editor).child(
                    Switch::new(SharedString::from(format!("mcp-enabled-{}", server.name)))
                        .small()
                        .checked(server.enabled)
                        .accessibility_label(format!("{} {}", s.t("mcpFieldEnabled"), server.name))
                        .on_change(cx.listener(move |this, checked: &bool, _, _| {
                            let name = toggle_name.clone();
                            let checked = *checked;
                            this.spawn(move |c| async move {
                                c.set_mcp_server_enabled(name, checked).await
                            });
                        })),
                ),
            );
        }
        div()
            .id("mcp-servers-scroll")
            .flex_1()
            .min_h_0()
            .child(rows)
            .overflow_y_scrollbar()
            .into_any_element()
    };

    panel(cx)
        .size_full()
        .p_5()
        .gap_4()
        .child(toolbar)
        .child(Separator::horizontal())
        .child(list)
}

fn connect(app: &LaniusApp, cx: &mut Context<LaniusApp>) -> impl IntoElement {
    let s = &app.state;
    let copied = app.copied == Some(Copied::McpClient);
    panel(cx)
        .size_full()
        .p_6()
        .gap_4()
        .child(
            h_flex()
                .gap_2()
                .child(
                    TabBar::new("mcp-client")
                        .pill()
                        .small()
                        .selected_index(s.mcp_client.clamp(0, 3) as usize)
                        .on_click(cx.listener(|this, ix: &usize, _, cx| {
                            let ix = *ix as i32;
                            this.state.mcp_client = ix;
                            this.spawn(move |c| async move { c.set_mcp_client(ix).await });
                            cx.notify();
                        }))
                        .children(CLIENTS.iter().map(|name| Tab::new().label(*name))),
                )
                .child(super::widgets::hint(
                    "mcp-connect",
                    s.t("mcpConnectDesc"),
                    cx,
                ))
                .child(div().flex_1())
                .child(
                    Button::new("copy-mcp-client")
                        .ghost()
                        .small()
                        .icon(if copied { Lucide::Check } else { Lucide::Copy })
                        .label(if copied { s.t("copied") } else { s.t("copy") })
                        .on_click(cx.listener(|this, _, _, cx| {
                            let code = this.state.mcp_client_code.clone();
                            this.copy(Copied::McpClient, code, cx);
                        })),
                ),
        )
        .child(div().flex_1().min_h_0().child(code_block(
            "mcp-client-code",
            s.mcp_client_code_display.clone(),
            cx,
        )))
}

fn segmented(
    id: &'static str,
    options: Vec<String>,
    selected: usize,
    on_select: impl Fn(&mut LaniusApp, usize) + 'static,
    cx: &mut Context<LaniusApp>,
) -> TabBar {
    TabBar::new(id)
        .segmented()
        .small()
        .selected_index(selected)
        .on_click(cx.listener(move |this, ix: &usize, _, cx| {
            on_select(this, *ix);
            cx.notify();
        }))
        .children(options.into_iter().map(|o| Tab::new().label(o)))
}

fn editor(app: &LaniusApp, _: &mut Window, cx: &mut Context<LaniusApp>) -> impl IntoElement {
    let s = &app.state;
    let f = &s.mcp_form;
    let is_new = f.original_name.is_empty();
    let kind = f.kind.as_str();
    let is_command = kind == "command";
    let is_url = kind == "url";
    let m = &app.mcp;

    let kind_tabs = segmented(
        "mcp-kind",
        vec![s.t("mcpKindCommand"), s.t("mcpKindUrl")],
        usize::from(is_url),
        |this, ix| {
            this.edit_mcp_form(|form| {
                form.kind = if ix == 1 { "url" } else { "command" }.into();
                if ix != 0 && form.scope == "project" {
                    form.scope = "shared".into();
                }
            })
        },
        cx,
    );

    let mut left = v_flex()
        .flex_1()
        .min_w_0()
        .gap_4()
        .child(field_with_hint(
            s.t("mcpFieldName"),
            Some(s.t("mcpFieldNameHint").into()),
            Input::new(&m.name),
            cx,
        ))
        .child(field(s.t("mcpFieldKind"), kind_tabs, cx));
    if is_command {
        left = left.child(field(s.t("mcpFieldCommand"), Input::new(&m.command), cx));
    }
    if is_url {
        left = left
            .child(field(s.t("mcpFieldUrl"), Input::new(&m.url), cx))
            .child(field(
                s.t("mcpFieldTransport"),
                segmented(
                    "mcp-transport",
                    vec!["Streamable HTTP".into(), "HTTP+SSE".into()],
                    usize::from(f.transport == "sse"),
                    |this, ix| {
                        this.edit_mcp_form(|form| {
                            form.transport = if ix == 1 { "sse" } else { "http" }.into()
                        })
                    },
                    cx,
                ),
                cx,
            ));
    }
    if is_command {
        left = left
            .child(field(s.t("mcpFieldArgs"), Textarea::new(&m.args), cx))
            .child(field(s.t("mcpFieldCwd"), Input::new(&m.cwd), cx));
    }

    let (scope_options, scope_ix, scopes): (Vec<String>, usize, &'static [&'static str]) =
        if is_command {
            (
                vec![
                    s.t("mcpScopeShared"),
                    s.t("mcpScopeProject"),
                    s.t("mcpScopeSession"),
                ],
                match f.scope.as_str() {
                    "project" => 1,
                    "session" => 2,
                    _ => 0,
                },
                &["shared", "project", "session"],
            )
        } else {
            (
                vec![s.t("mcpScopeShared"), s.t("mcpScopeSession")],
                usize::from(f.scope == "session"),
                &["shared", "session"],
            )
        };

    let mut right = v_flex().flex_1().min_w_0().gap_4();
    if is_url {
        right = right.child(field(s.t("mcpFieldHeaders"), Textarea::new(&m.headers), cx));
    } else {
        right = right.child(field(s.t("mcpFieldEnv"), Textarea::new(&m.env), cx));
    }
    right = right
        .child(field_with_hint(
            s.t("mcpFieldScope"),
            Some(s.t("mcpScopeHint").into()),
            segmented(
                "mcp-scope",
                scope_options,
                scope_ix,
                move |this, ix| {
                    let scope = scopes.get(ix).copied().unwrap_or("shared");
                    this.edit_mcp_form(|form| form.scope = scope.into())
                },
                cx,
            ),
            cx,
        ))
        .child(field(
            s.t("mcpFieldIdle"),
            Input::new(&m.idle_timeout).w_32(),
            cx,
        ))
        .child(
            Switch::new("mcp-cache-lists")
                .checked(f.cache_lists)
                .label(s.t("mcpFieldCache"))
                .on_change(cx.listener(|this, checked: &bool, _, cx| {
                    let checked = *checked;
                    this.edit_mcp_form(|form| form.cache_lists = checked);
                    cx.notify();
                })),
        );

    let saving = s.mcp_saving;
    let footer = h_flex()
        .gap_2()
        .when(!is_new, |this| {
            this.child(
                Button::new("mcp-delete")
                    .danger()
                    .small()
                    .icon(Lucide::Trash)
                    .label(format!("{}…", s.t("mcpDelete")))
                    .disabled(saving)
                    .on_click(
                        cx.listener(|this, _, window, cx| this.confirm_delete_server(window, cx)),
                    ),
            )
        })
        .child(div().flex_1())
        .child(
            Button::new("mcp-cancel")
                .small()
                .label(s.t("mcpCancel"))
                .disabled(saving)
                .on_click(cx.listener(|this, _, _, cx| this.close_mcp_editor(cx))),
        )
        .child(
            Button::new("mcp-save")
                .primary()
                .small()
                .icon(Lucide::Check)
                .label(s.t("mcpSave"))
                .loading(saving)
                .disabled(saving)
                .on_click(cx.listener(|this, _, _, _| {
                    let form = this.state.mcp_form.clone();
                    this.spawn(move |c| async move { c.save_mcp_server(form).await });
                })),
        );

    panel(cx)
        .size_full()
        .p_6()
        .gap_4()
        .child(
            h_flex()
                .justify_between()
                .child(super::widgets::section_title(
                    None,
                    if is_new {
                        s.t("mcpAddServer")
                    } else {
                        s.t("mcpEditServer")
                    },
                    cx,
                ))
                .child(
                    Switch::new("mcp-form-enabled")
                        .checked(f.enabled)
                        .label(s.t("mcpFieldEnabled"))
                        .on_change(cx.listener(|this, checked: &bool, _, cx| {
                            let checked = *checked;
                            this.edit_mcp_form(|form| form.enabled = checked);
                            cx.notify();
                        })),
                ),
        )
        .child(Separator::horizontal())
        .child(
            div()
                .id("mcp-editor-scroll")
                .flex_1()
                .min_h_0()
                .child(
                    h_flex()
                        .items_start()
                        .gap_8()
                        .pr_3()
                        .child(left)
                        .child(right),
                )
                .overflow_y_scrollbar(),
        )
        .when(!s.mcp_form_error.is_empty(), |this| {
            this.child(error_text(s.mcp_form_error.clone(), cx))
        })
        .child(Separator::horizontal())
        .child(footer)
}
