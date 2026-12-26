//! Dashboard: gateway status and credit usage, plus copyable API examples.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::progress::ProgressCircle;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, StyledExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::*;
use gpui_kit::{Context, IntoElement, Window, div, rems};

use super::Lucide;
use super::app::{Copied, LaniusApp};
use super::widgets::{code_block, muted, panel};

const API_FLAVORS: [&str; 3] = ["Chat Completions", "Responses", "Anthropic"];
const SNIPPETS: [&str; 3] = ["cURL", "Python", "TypeScript"];

pub fn render(
    app: &LaniusApp,
    window: &mut Window,
    cx: &mut Context<LaniusApp>,
) -> impl IntoElement {
    v_flex()
        .size_full()
        .gap_4()
        .child(status_card(app, window, cx))
        .child(examples(app, window, cx))
}

fn status_card(app: &LaniusApp, window: &Window, cx: &mut Context<LaniusApp>) -> impl IntoElement {
    let s = &app.state;
    let usage = &s.usage;
    let show_credits = s.is_running && usage.loaded && usage.has_quota;
    let ring_color = if usage.percent >= 90 {
        cx.theme().danger
    } else if usage.percent >= 70 {
        cx.theme().warning
    } else {
        cx.theme().primary
    };

    let status_text = power_button(app, window, cx).into_any_element();

    // Shown left of the ring only when usage could not be loaded.
    let usage_error = (s.is_running && !show_credits && !usage.error.is_empty())
        .then(|| muted(usage.error.clone(), cx));

    // Plan, credits, overage and reset date, shown when hovering the ring.
    let mut tooltip_lines: Vec<(String, bool)> = Vec::new();
    if !usage.plan.is_empty() {
        tooltip_lines.push((usage.plan.clone(), true));
    }
    tooltip_lines.push((format!("{} / {}", usage.used_text, usage.limit_text), false));
    if usage.has_overage {
        let state = if usage.overage_enabled {
            s.t("usageOverageOn")
        } else {
            s.t("usageOverageOff")
        };
        tooltip_lines.push((format!("{}: {state}", s.t("usageOverage")), false));
    }
    if !usage.reset_date.is_empty() {
        tooltip_lines.push((
            format!("{} {}", s.t("usageResets"), usage.reset_date),
            false,
        ));
    }

    panel(cx).px_6().py_5().child(
        // Fixed height so the card does not change size when the credit
        // ring appears or disappears with the running state.
        h_flex()
            .h_24()
            .justify_between()
            .items_center()
            .gap_4()
            .child(status_text)
            .when_some(usage_error, |this, error| this.child(error))
            .when(show_credits, |this| {
                this.child(
                    div()
                        .id("credit-ring-hover")
                        .rounded_full()
                        .tooltip(move |window, cx| {
                            let lines = tooltip_lines.clone();
                            gpui_kit::component::tooltip::Tooltip::element(move |_, _| {
                                v_flex()
                                    .gap_1()
                                    .children(lines.iter().map(|(text, strong)| {
                                        div()
                                            .when(*strong, |this| this.font_semibold())
                                            .child(text.clone())
                                    }))
                            })
                            .build(window, cx)
                        })
                        .child(
                            // A ghost Button so the refresh is reachable from
                            // the keyboard; the tooltip lives on the wrapper
                            // because it has several lines.
                            Button::new("refresh-usage")
                                .ghost()
                                .rounded(cx.theme().radius_full())
                                .size_24()
                                .p_0()
                                .accessibility_label(format!("{}%", usage.percent))
                                // While refreshing the ring keeps its value and
                                // dims; no spinner, which crowded the label.
                                .when(usage.loading, |this| this.opacity(0.5))
                                .when(!usage.loading, |this| {
                                    this.on_click(cx.listener(|this, _, _, _| {
                                        this.spawn(|c| async move {
                                            c.refresh_usage(false).await;
                                            c.refresh_models().await;
                                        })
                                    }))
                                })
                                .child(
                                    ProgressCircle::new("credit-ring")
                                        .value(usage.percent as f32)
                                        .color(ring_color)
                                        .size_24()
                                        .child(
                                            div()
                                                .size_full()
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .text_xl()
                                                .font_semibold()
                                                .child(format!("{}%", usage.percent)),
                                        ),
                                ),
                        ),
                )
            }),
    )
}

fn examples(app: &LaniusApp, _: &mut Window, cx: &mut Context<LaniusApp>) -> impl IntoElement {
    let s = &app.state;
    let flavor = s.api_flavor.clamp(0, 2) as usize;
    let snippet = s.snippet.clamp(0, 2) as usize;
    let copied = app.copied == Some(Copied::Example);

    panel(cx)
        .flex_1()
        .min_h_0()
        .p_6()
        .gap_4()
        .child(
            h_flex()
                .justify_between()
                .gap_4()
                .child(super::widgets::section_title(None, s.t("apiExamples"), cx))
                .child(
                    TabBar::new("api-flavor")
                        .segmented()
                        .small()
                        .selected_index(flavor)
                        .on_click(cx.listener(move |this, ix: &usize, _, cx| {
                            let ix = *ix as i32;
                            let snippet = this.state.snippet;
                            this.state.api_flavor = ix;
                            this.spawn(move |c| async move {
                                c.set_example_selection(ix, snippet).await
                            });
                            cx.notify();
                        }))
                        .children(API_FLAVORS.iter().map(|name| Tab::new().label(*name))),
                ),
        )
        .child(
            h_flex()
                .justify_between()
                .child(
                    TabBar::new("snippet")
                        .pill()
                        .small()
                        .selected_index(snippet)
                        .on_click(cx.listener(move |this, ix: &usize, _, cx| {
                            let ix = *ix as i32;
                            let flavor = this.state.api_flavor;
                            this.state.snippet = ix;
                            this.spawn(move |c| async move {
                                c.set_example_selection(flavor, ix).await
                            });
                            cx.notify();
                        }))
                        .children(SNIPPETS.iter().map(|name| Tab::new().label(*name))),
                )
                .child(
                    Button::new("copy-example")
                        .ghost()
                        .small()
                        .icon(if copied { Lucide::Check } else { Lucide::Copy })
                        .label(if copied { s.t("copied") } else { s.t("copy") })
                        .on_click(cx.listener(|this, _, _, cx| {
                            let code = this.state.example_code.clone();
                            this.copy(Copied::Example, code, cx);
                        })),
                ),
        )
        .child(div().flex_1().min_h_0().child(code_block(
            "example-code",
            s.example_code_display.clone(),
            cx,
        )))
}

/// The big ONLINE/STOPPED label, which is also the start/stop control.
fn power_button(app: &LaniusApp, window: &Window, cx: &mut Context<LaniusApp>) -> impl IntoElement {
    let s = &app.state;
    let running = s.is_running;
    let busy = s.busy() || s.is_restarting;
    let enabled = !busy && (running || s.can_start);
    let label = if s.is_starting {
        s.t("starting")
    } else if s.is_stopping {
        s.t("stopping")
    } else if running {
        s.t("online")
    } else {
        s.t("stopped")
    };
    let hint = if running {
        s.t("stopServer")
    } else {
        s.t("startServer")
    };
    let color = if running {
        cx.theme().foreground
    } else {
        cx.theme().muted_foreground
    };

    let icon = if busy {
        gpui_kit::component::spinner::Spinner::new()
            .with_size(rems(2.25).to_pixels(window.rem_size()))
            .color(color)
            .into_any_element()
    } else {
        Icon::new(Lucide::Power)
            .size_9()
            .text_color(if running { cx.theme().success } else { color })
            .into_any_element()
    };

    // A ghost Button so it is focusable and announced as a button; the
    // default sizing is replaced to fit the display-size label.
    Button::new(("power-button", usize::from(running)))
        .ghost()
        .rounded(cx.theme().radius_lg)
        .h_auto()
        .px_3()
        .py_1()
        .ml_neg_3()
        .text_color(color)
        .disabled(!enabled && !busy)
        .accessibility_label(label.clone())
        .tooltip(hint)
        // Sized on the content: Button sets its own text size on its label row.
        .child(
            h_flex()
                .gap_3()
                // 4xl on Tailwind's scale; GPUI's helpers stop at 3xl.
                .text_size(rems(2.25))
                .font_bold()
                .child(icon)
                .child(label),
        )
        .when(enabled, |this| {
            this.on_click(cx.listener(move |this, _, _, _| {
                if running {
                    this.spawn(|c| async move { c.stop_server().await });
                } else {
                    this.spawn(|c| async move { c.start_server().await });
                }
            }))
        })
}
