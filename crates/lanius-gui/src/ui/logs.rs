//! Logs page: live gateway output with follow, export and clear.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, StyledExt as _, h_flex,
    separator::Separator, v_flex,
};
use std::rc::Rc;

use gpui_kit::TestSupportExt as _;
use gpui_kit::base::SelectableText;
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenuItem};
use gpui_kit::prelude::*;
use gpui_kit::{Context, IntoElement, SharedString, Window, div, list};

use super::Lucide;
use super::app::LaniusApp;
use super::widgets::{empty_state, muted, panel};
use crate::controller::copy_to_clipboard;
use crate::types::LogRow;

pub fn render(app: &LaniusApp, _: &mut Window, cx: &mut Context<LaniusApp>) -> impl IntoElement {
    let s = &app.state;
    let has_logs = !s.logs.is_empty();
    let follow = app.log_follow;

    let toolbar = h_flex()
        .px_6()
        .py_4()
        .justify_between()
        .child(
            h_flex()
                .gap_3()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .size_8()
                        .rounded(cx.theme().radius)
                        .bg(cx.theme().muted)
                        .child(
                            Icon::new(Lucide::Terminal)
                                .small()
                                .text_color(cx.theme().muted_foreground),
                        ),
                )
                .child(
                    v_flex()
                        .child(div().text_sm().font_medium().child(s.t("systemOutput")))
                        .child(muted(s.logs_count_text.clone(), cx)),
                ),
        )
        .child(
            h_flex()
                .gap_2()
                .child(
                    Switch::new("log-follow")
                        .small()
                        .checked(follow)
                        .label(if follow { s.t("live") } else { s.t("paused") })
                        .on_change(cx.listener(|this, checked: &bool, _, cx| {
                            this.set_log_follow(*checked, cx)
                        })),
                )
                .child(
                    Button::new("export-logs")
                        .ghost()
                        .small()
                        .icon(Lucide::Download)
                        .disabled(!has_logs)
                        .accessibility_label("Export logs")
                        .on_click(cx.listener(|this, _, _, cx| this.export_logs(cx))),
                )
                .child(
                    Button::new("clear-logs")
                        .ghost()
                        .small()
                        .icon(Lucide::Trash)
                        .disabled(!has_logs)
                        .accessibility_label("Clear logs")
                        .on_click(cx.listener(|this, _, _, _| {
                            this.spawn(|c| async move { c.clear_logs().await })
                        })),
                ),
        );

    let body = if has_logs {
        let rows = Rc::new(s.logs.clone());
        let mono = cx.theme().mono_font_family.clone();
        let muted_color = cx.theme().muted_foreground;
        let copy_entry = SharedString::from(s.t("logCopyEntry"));
        let copy_all = SharedString::from(s.t("logCopyAll"));
        div()
            .flex_1()
            .min_h_0()
            .relative()
            .child(
                list(app.logs.clone(), move |ix, _, _| {
                    let Some(row) = rows.get(ix) else {
                        return div().into_any_element();
                    };
                    // Each line is its own run; the window selection joins runs
                    // in paint order, so a drag across lines selects them all
                    // and Cmd/Ctrl-C copies it.
                    let line = row_line(row);
                    let all = rows.clone();
                    let (copy_entry, copy_all) = (copy_entry.clone(), copy_all.clone());
                    h_flex()
                        .id(("log-row", ix))
                        .test_support()
                        .w_full()
                        .items_start()
                        .gap_3()
                        .px_6()
                        .py_0p5()
                        .font_family(mono.clone())
                        .text_xs()
                        .when(!row.time.is_empty(), |this| {
                            this.child(div().flex_shrink_0().text_color(muted_color).child(
                                SelectableText::new("time", row.time.clone()).in_paint_order(),
                            ))
                        })
                        .child(
                            div().flex_1().min_w_0().child(
                                SelectableText::new("text", row.text.clone()).in_paint_order(),
                            ),
                        )
                        .context_menu(move |menu, _, _| {
                            let line = line.clone();
                            let all = all.clone();
                            menu.item(
                                PopupMenuItem::new(copy_entry.clone())
                                    .icon(Lucide::Copy)
                                    .on_click(move |_, _, _| copy_to_clipboard(&line)),
                            )
                            .item(
                                PopupMenuItem::new(copy_all.clone()).on_click(move |_, _, _| {
                                    let text =
                                        all.iter().map(row_line).collect::<Vec<_>>().join("\n");
                                    copy_to_clipboard(&text)
                                }),
                            )
                        })
                        .into_any_element()
                })
                .size_full()
                .py_2(),
            )
            .vertical_scrollbar(&app.logs)
            .into_any_element()
    } else {
        empty_state(Icon::new(Lucide::List), s.t("noLogsAvailable"), cx).into_any_element()
    };

    panel(cx)
        .size_full()
        .overflow_hidden()
        .child(toolbar)
        .child(Separator::horizontal())
        .child(body)
}

/// One log entry as copied: `HH:MM:SS  message`, or just the message.
fn row_line(row: &LogRow) -> String {
    if row.time.is_empty() {
        row.text.clone()
    } else {
        format!("{}  {}", row.time, row.text)
    }
}
